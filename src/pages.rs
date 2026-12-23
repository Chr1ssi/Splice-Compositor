//! Workspaces slide sideways when a monitor shows another one: the one it showed moves out, the new one moves in
//! beside it. The higher number comes in from the right, the gaming workspace is the last.
//!
//! Windows of a hidden workspace are not on the screen for anything but drawing: they have no frame and are not in
//! the space. Those moving out keep the frame they had for as long as they are drawn (see `Page::Departing`).
use smithay::{
    desktop::{Space, Window},
    output::Output,
    utils::{Physical, Rectangle, Scale},
};
use splice_layout::{GAMING, Rect};
use std::time::Instant;

use crate::{
    State,
    desktop::{Desktop, Managed, Timings, WindowId, ease_out, progress},
};

/// What one output shows, to notice another workspace however it came there.
pub struct Shown {
    output: Output,
    workspace: usize,
    turn: Option<Turn>,
}

/// An output on its way from one workspace to another.
struct Turn {
    way: Way,
    since: Instant,
    /// The windows of the workspace moving out, front to back.
    departing: Vec<WindowId>,
}

/// Where the two workspaces of a turn are, in widths of the output. They stay side by side.
#[derive(Clone, Copy)]
struct Way {
    /// Where the arriving one starts.
    start: f64,
    /// Which side of the departing one it is on: 1 right, -1 left.
    side: f64,
}

impl Way {
    /// From workspace `old` to `new`; `on_the_way`: where `old` still is, itself arriving.
    /// shortcut: a third workspace, still moving out for `old`, is gone at once; keep a list if that ever shows.
    fn new(old: usize, new: usize, on_the_way: f64) -> Self {
        let order = |number: usize| (number == GAMING, number);
        let side = if order(new) > order(old) { 1.0 } else { -1.0 };
        Self { start: on_the_way + side, side }
    }

    /// The arriving workspace at `t` of the time (0 to 1). No spring: past its place it would leave a gap.
    fn arriving(self, t: f64) -> f64 {
        self.start * (1.0 - ease_out(t))
    }

    fn departing(self, t: f64) -> f64 {
        self.arriving(t) - self.side
    }
}

/// How a window takes part when its monitor shows another workspace.
#[derive(Clone, Copy, Default)]
pub enum Page {
    /// Not at all: it is where it is (a sticky window comes along).
    #[default]
    Still,
    /// It moves in with its workspace.
    Arriving,
    /// It moves out with its workspace: the frame (and border) it had, and whether it had the focus.
    Departing { frame: (Rect, i32), focused: bool },
}

impl Desktop {
    /// Before the layout puts the windows `visible` on the screen: every output that shows another workspace than
    /// before begins to `slide` to it, or just shows it.
    pub fn turn_pages(&mut self, space: &Space<Window>, outputs: &[Output], visible: &[WindowId], slide: bool, timings: Timings) {
        self.shown.retain(|shown| outputs.contains(&shown.output));
        for (index, (output, monitor)) in outputs.iter().zip(&self.desk.monitors).enumerate() {
            let workspace = monitor.workspaces.current().number;
            let Some(shown) = self.shown.iter_mut().find(|shown| &shown.output == output) else {
                self.shown.push(Shown { output: output.clone(), workspace, turn: None });
                continue;
            };
            let old = std::mem::replace(&mut shown.workspace, workspace);
            if old == workspace {
                continue;
            }
            let on_the_way = shown.turn.take().map_or(0.0, |turn| turn.way.arriving(progress(turn.since, timings.workspace)));
            // Front to back, as they were on the screen.
            let order: Vec<&Window> = space.elements().rev().collect();
            let mut departing = Vec::new();
            for m in self.windows.iter_mut().filter(|m| self.desk.locate(&m.id).is_some_and(|(on, _)| on == index)) {
                m.page = match (m.frame, visible.contains(&m.id)) {
                    (Some(frame), false) if slide => {
                        departing.push((order.iter().position(|window| **window == m.window), m.id));
                        Page::Departing { frame, focused: m.border_color == self.appearance.active_border.0 }
                    }
                    // One whose client has not drawn yet would be an empty frame: it grows in once it has.
                    (None, true) if slide && m.has_picture() => Page::Arriving,
                    _ => Page::Still,
                };
            }
            departing.sort_unstable();
            if slide {
                let departing = departing.into_iter().map(|(_, id)| id).collect();
                shown.turn = Some(Turn { way: Way::new(old, workspace, on_the_way), since: Instant::now(), departing });
            }
        }
    }

    /// The output is on its way to another workspace. The frame that shows it there ends this (see `move_pages`),
    /// however late it comes: none stays halfway.
    pub fn turning(&self, output: &Output) -> bool {
        self.shown.iter().any(|shown| &shown.output == output && shown.turn.is_some())
    }

    /// The windows moving out on `output`, front to back.
    pub fn departing(&self, output: &Output) -> impl Iterator<Item = &Managed> {
        let turn = self.shown.iter().find(|shown| &shown.output == output).and_then(|shown| shown.turn.as_ref());
        let ids = turn.map_or(&[][..], |turn| &turn.departing[..]);
        ids.iter().filter_map(|id| self.get(*id)).filter(|m| matches!(m.page, Page::Departing { .. }))
    }
}

impl State {
    /// Move the windows on `output` to where their workspaces are now. Once for every frame: at this speed what
    /// belongs to a window would come apart if each part looked at the clock for itself.
    pub fn move_pages(&mut self, output: &Output) {
        let Some(monitor) = self.outputs.iter().position(|e| &e.output == output) else { return };
        let Some(width) = self.space.output_geometry(output).map(|geo| f64::from(geo.size.w)) else { return };
        let timings = Timings::of(&self.config.effects);
        let mut offsets = None;
        if let Some(shown) = self.desktop.shown.iter_mut().find(|shown| &shown.output == output)
            && let Some(turn) = &shown.turn
        {
            let t = progress(turn.since, timings.workspace);
            if t < 1.0 {
                let pixels = |place: f64| (place * width).round() as i32;
                offsets = Some((pixels(turn.way.arriving(t)), pixels(turn.way.departing(t))));
            } else {
                shown.turn = None;
            }
        }
        let desk = &self.desktop.desk;
        for m in self.desktop.windows.iter_mut().filter(|m| desk.locate(&m.id).is_none_or(|(on, _)| on == monitor)) {
            m.page_offset = match (m.page, offsets) {
                (Page::Arriving, Some((arriving, _))) => arriving,
                (Page::Departing { .. }, Some((_, departing))) => departing,
                _ => {
                    m.page = Page::Still;
                    0
                }
            };
        }
    }
}

/// The part of an output's `area` (from its corner, in output pixels) that a workspace `offset` logical pixels off its
/// place shows in: what a scrolled workspace has beyond its edge must not reach into the one beside it.
pub fn page_area(area: Rectangle<i32, Physical>, offset: i32, scale: f64) -> Rectangle<i32, Physical> {
    let mut page = area;
    page.loc.x += (f64::from(offset) * Scale::from(scale).x).round() as i32;
    page.intersection(area).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_higher_workspace_comes_from_the_right_and_the_gaming_one_is_the_last() {
        for (old, new, side) in [(1, 2, 1.0), (2, 1, -1.0), (9, GAMING, 1.0), (GAMING, 1, -1.0)] {
            let way = Way::new(old, new, 0.0);
            assert_eq!((way.arriving(0.0), way.departing(0.0)), (side, 0.0), "{old} to {new}");
            assert_eq!((way.arriving(1.0), way.departing(1.0)), (0.0, -side), "{old} to {new}");
        }
    }

    #[test]
    fn turning_back_or_on_halfway_does_not_jump() {
        let way = Way::new(1, 2, 0.0);
        let (one, two) = (way.departing(0.3), way.arriving(0.3));
        // Back to 1, which arrives from where it is; 2 departs from where it is.
        let back = Way::new(2, 1, two);
        assert!((back.arriving(0.0) - one).abs() < 1e-9 && (back.departing(0.0) - two).abs() < 1e-9);
        let on = Way::new(2, 3, two);
        assert!((on.arriving(0.0) - two - 1.0).abs() < 1e-9 && (on.departing(0.0) - two).abs() < 1e-9);
    }

    #[test]
    fn a_page_ends_where_the_next_one_begins() {
        let area = Rectangle::from_size((1000, 600).into());
        let (left, right) = (page_area(area, -300, 1.0), page_area(area, 700, 1.0));
        assert_eq!((left.loc.x, left.size.w), (0, 700));
        assert_eq!((right.loc.x, right.size.w), (700, 300));
        assert!(page_area(area, -1000, 1.0).is_empty());
        assert_eq!(page_area(area, 0, 1.5), area);
    }
}
