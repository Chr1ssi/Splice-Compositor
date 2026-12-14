//! The bar at the top of every monitor: rounded islands with the workspaces on the left, media
//! and clock in the middle, recording, status and power on the right. The cyberdeck joins the middle and the right
//! into one island each, their parts parted by thin dividers.
use crate::{
    Align, Color, Measure, Node, Rect, Scene, Shape, TextStyle, Theme,
    i18n::Language,
    scene::Picture,
    theme::{BAR_HEIGHT, BAR_MARGIN, ISLAND_HEIGHT, SELECTED_WASH},
};

/// Height of a button.
pub const BUTTON_HEIGHT: f32 = 26.0;
pub(crate) const BUTTON_TEXT: TextStyle = TextStyle::new(14.0);
/// Space between the buttons of an island.
const SPACING: f32 = 2.0;
/// Space between islands.
const ISLAND_SPACING: f32 = 8.0;
/// Distance of the outer islands from the monitor's edges.
const EDGE: f32 = 8.0;
/// The room a divider between the parts of a joined island takes: a pixel with six on either side.
const DIVIDER: f32 = 13.0;
/// The divider's height and opacity (of the text color).
const DIVIDER_HEIGHT: f32 = 14.0;
const DIVIDER_ALPHA: f32 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Workspace {
    /// 0 is the gaming workspace.
    pub number: u32,
    pub occupied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Audio {
    /// 0.0 to 1.0.
    pub volume: f32,
    pub muted: bool,
}

/// A tray item the bar shows (one that is not passive).
#[derive(Clone, Debug, PartialEq)]
pub struct TrayIcon {
    pub picture: Option<Picture>,
    /// It needs attention: a ring in the accent color.
    pub attention: bool,
}

/// The panels the bar's buttons open; their button looks selected while one is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Media,
    Calendar,
    Control,
    Notifications,
    Audio,
}

/// What the bar of one monitor shows.
#[derive(Clone, Debug, PartialEq)]
pub struct BarModel {
    /// The monitor's width in logical pixels.
    pub width: f32,
    pub workspaces: Vec<Workspace>,
    pub active: Option<u32>,
    pub scratchpad_visible: bool,
    pub scratchpad_occupied: bool,
    /// The title of the playing media player; no media island without one.
    pub media: Option<String>,
    pub clock: String,
    pub capturing: bool,
    /// The tray items that are not passive, in their order.
    pub tray: Vec<TrayIcon>,
    /// Bluetooth and night light, as icons.
    pub control_icon: String,
    pub notifications: usize,
    /// The default output's volume; `None` without one.
    pub audio: Option<Audio>,
    pub open_panel: Option<Panel>,
    pub power_open: bool,
    pub hover: Option<BarTarget>,
    pub language: Language,
}

/// What a click on the bar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTarget {
    /// Between the islands: nothing, but the click does not reach a window either.
    Background,
    Workspace(u32),
    NewWorkspace,
    Scratchpad,
    /// The tray item at this index of `BarModel::tray`.
    Tray(usize),
    Panel(Panel),
    Power,
}

/// A `BarButton` before it is placed.
struct Button {
    text: String,
    width: f32,
    icons: bool,
    selected: bool,
    marked: bool,
    /// The text's color where the button is neither selected nor lit (the cyberdeck's quieter media title and power
    /// button).
    tint: Option<Color>,
    target: BarTarget,
}

/// What an island holds.
enum Content {
    Buttons(Vec<Button>),
    /// A plain text with eight pixels of padding on either side (the recording indicator).
    Text {
        text: String,
        color: Color,
    },
    /// Tray icons, a 26 pixel circle each.
    Tray(Vec<TrayIcon>),
}

impl Button {
    /// A button as wide as its text plus 16 pixels (`implicitWidth`). A selected button's text is bold; the button
    /// is always as wide as that, so that selecting it moves nothing in a font whose bold is wider.
    fn fit(measure: &mut impl Measure, text: String, icons: bool, target: BarTarget, selected: bool) -> Self {
        let width = measure.width(&text, BUTTON_TEXT.icons(icons).bold(true)).ceil() + 16.0;
        Self { text, width, icons, selected, marked: false, tint: None, target }
    }

    fn fixed(text: String, width: f32, target: BarTarget) -> Self {
        Self { text, width, icons: false, selected: false, marked: false, tint: None, target }
    }

    fn selected(self, selected: bool) -> Self {
        Self { selected, ..self }
    }

    fn marked(self, marked: bool) -> Self {
        Self { marked, ..self }
    }

    fn tinted(self, tint: Option<Color>) -> Self {
        Self { tint, ..self }
    }
}

impl Content {
    /// Its width without the island's padding.
    fn width(&self, measure: &mut impl Measure) -> f32 {
        match self {
            Content::Buttons(buttons) => buttons.iter().map(|b| b.width).sum::<f32>() + SPACING * buttons.len().saturating_sub(1) as f32,
            Content::Text { text, .. } => measure.width(text, BUTTON_TEXT.bold(true)).ceil() + 16.0,
            Content::Tray(icons) => 26.0 * icons.len() as f32 + SPACING * icons.len().saturating_sub(1) as f32,
        }
    }
}

/// The width of an island holding `parts`: four pixels of padding on either side and a divider between two parts.
fn island_width(parts: &[Content], measure: &mut impl Measure) -> f32 {
    parts.iter().map(|part| part.width(measure)).sum::<f32>() + 8.0 + DIVIDER * parts.len().saturating_sub(1) as f32
}

/// The command center button's icon: Bluetooth when its adapter is on (`powered`, devices connected) and the
/// night light when it is on, else a gear.
pub fn control_icon(bluetooth: Option<(bool, usize)>, night_light: bool) -> String {
    let mut icons = Vec::new();
    if let Some((true, connected)) = bluetooth {
        icons.push(if connected > 0 { "󰂱" } else { "󰂯" });
    }
    if night_light {
        icons.push("󰖔");
    }
    if icons.is_empty() { "󰒓".into() } else { icons.join(" ") }
}

/// The volume after `steps` wheel notches over the audio button (5 % each).
pub fn scrolled_volume(volume: f32, steps: f32) -> f32 {
    (volume + steps * 0.05).clamp(0.0, 1.0)
}

/// The bar's picture and click targets for `model`.
pub fn scene(model: &BarModel, theme: &Theme, measure: &mut impl Measure) -> Scene<BarTarget> {
    let mut scene = Scene::new(model.width, BAR_HEIGHT);
    scene.target(Rect::new(0.0, 0.0, model.width, BAR_HEIGHT), BarTarget::Background);
    let tr = |text| model.language.tr(text);
    let deck = theme.shape == Shape::Chamfer;

    let label = |number: u32| match number {
        0 => "G".to_owned(),
        number if deck => format!("{number:02}"),
        number => number.to_string(),
    };
    // All as wide as the widest label set bold (an occupied or selected one is), and 26 pixels at least.
    let widest = model.workspaces.iter().map(|w| measure.width(&label(w.number), BUTTON_TEXT.bold(true))).fold(0.0, f32::max);
    let width = (widest.ceil() + 12.0).max(26.0);
    let mut workspaces: Vec<Button> = model
        .workspaces
        .iter()
        .map(|w| {
            Button::fixed(label(w.number), width, BarTarget::Workspace(w.number))
                .selected(model.active == Some(w.number))
                .marked(w.occupied)
        })
        .collect();
    workspaces.push(Button::fixed("+".into(), width, BarTarget::NewWorkspace));
    if model.scratchpad_occupied {
        workspaces.push(Button::fixed("S".into(), width, BarTarget::Scratchpad).selected(model.scratchpad_visible).marked(true));
    }

    let mut middle = Vec::new();
    if let Some(title) = &model.media {
        let button = Button::fixed(format!("󰎆 {title}"), (model.width * 0.24).min(260.0), BarTarget::Panel(Panel::Media));
        let button = button.selected(model.open_panel == Some(Panel::Media)).tinted(deck.then_some(theme.muted));
        middle.push(Content::Buttons(vec![button]));
    }
    let open = |p: Panel| model.open_panel == Some(p);
    let clock = Button::fit(measure, model.clock.clone(), false, BarTarget::Panel(Panel::Calendar), open(Panel::Calendar));
    middle.push(Content::Buttons(vec![clock]));

    let mut right = Vec::new();
    if model.capturing {
        right.push(Content::Text { text: "󰑊 Rec".into(), color: theme.alert });
    }
    // Tray icons belong to other applications; the shell's own status sits apart.
    if !model.tray.is_empty() {
        right.push(Content::Tray(model.tray.clone()));
    }
    let panel = |panel: Panel| BarTarget::Panel(panel);
    let notifications = if model.notifications > 0 { format!("󰂚 {}", model.notifications) } else { "󰂜".into() };
    let audio = match model.audio {
        None => "󰕾 —".to_owned(),
        Some(Audio { muted: true, .. }) => format!("󰖁 {}", tr("Stumm")),
        Some(Audio { volume, .. }) => format!("󰕾 {} %", (volume * 100.0).round()),
    };
    right.push(Content::Buttons(vec![
        Button::fit(measure, model.control_icon.clone(), true, panel(Panel::Control), open(Panel::Control)),
        Button::fit(measure, notifications, false, panel(Panel::Notifications), open(Panel::Notifications)),
        Button::fit(measure, audio, false, panel(Panel::Audio), open(Panel::Audio)),
    ]));
    let power = Button::fit(measure, "⏻".into(), true, BarTarget::Power, model.power_open);
    right.push(Content::Buttons(vec![power.tinted(deck.then_some(theme.muted))]));

    // Each part its own island, or in the cyberdeck the middle's and the right's parts joined into one each.
    let group = |parts: Vec<Content>| -> Vec<Vec<Content>> {
        if deck { if parts.is_empty() { Vec::new() } else { vec![parts] } } else { parts.into_iter().map(|part| vec![part]).collect() }
    };
    let (middle, right) = (group(middle), group(right));
    let row_width = |islands: &[Vec<Content>], measure: &mut _| {
        islands.iter().map(|i| island_width(i, measure)).sum::<f32>() + ISLAND_SPACING * islands.len().saturating_sub(1) as f32
    };
    island(&mut scene, model, theme, EDGE, vec![Content::Buttons(workspaces)], measure);
    let mut x = (model.width - row_width(&middle, measure)) / 2.0;
    for parts in middle {
        x += island(&mut scene, model, theme, x, parts, measure) + ISLAND_SPACING;
    }
    let mut x = model.width - EDGE - row_width(&right, measure);
    for parts in right {
        x += island(&mut scene, model, theme, x, parts, measure) + ISLAND_SPACING;
    }
    scene
}

/// Draw an island at `x` with its parts, a divider between two, and return its width.
fn island(scene: &mut Scene<BarTarget>, model: &BarModel, theme: &Theme, x: f32, parts: Vec<Content>, measure: &mut impl Measure) -> f32 {
    let width = island_width(&parts, measure);
    let rect = Rect::new(x, BAR_MARGIN, width, ISLAND_HEIGHT);
    scene.push(Node::Rect { rect, radius: ISLAND_HEIGHT / 2.0, fill: theme.glass(), border: Some((1.0, theme.glass_border())) });
    let mut left = x + 4.0;
    for (index, part) in parts.into_iter().enumerate() {
        if index > 0 {
            let divider = Rect::new(left + (DIVIDER - 1.0) / 2.0, rect.y + (ISLAND_HEIGHT - DIVIDER_HEIGHT) / 2.0, 1.0, DIVIDER_HEIGHT);
            scene.push(Node::Rect { rect: divider, radius: 0.0, fill: theme.text.with_alpha(DIVIDER_ALPHA), border: None });
            left += DIVIDER;
        }
        let part_width = part.width(measure);
        draw_part(scene, model, theme, Rect::new(left, rect.y, part_width, ISLAND_HEIGHT), part);
        left += part_width;
    }
    width
}

/// Draw an island's part in `area`, the island's height and the part's width.
fn draw_part(scene: &mut Scene<BarTarget>, model: &BarModel, theme: &Theme, area: Rect, part: Content) {
    let (x, top) = (area.x, area.y + (ISLAND_HEIGHT - BUTTON_HEIGHT) / 2.0);
    match part {
        Content::Text { text, color } => {
            let rect = Rect::new(x + 8.0, top, area.w - 16.0, BUTTON_HEIGHT);
            scene.push(Node::Label { rect, text, style: BUTTON_TEXT.bold(true), color, align: Align::Left });
        }
        Content::Tray(icons) => {
            let mut left = x;
            for (index, icon) in icons.into_iter().enumerate() {
                let rect = Rect::new(left, top, 26.0, BUTTON_HEIGHT);
                let target = BarTarget::Tray(index);
                let fill = if model.hover == Some(target) { theme.surface } else { Color::TRANSPARENT };
                let border = icon.attention.then_some((1.0, theme.accent));
                scene.push(Node::Rect { rect, radius: 13.0, fill, border });
                if let Some(picture) = icon.picture {
                    scene.push(Node::Image { rect: Rect::new(rect.x + 4.0, rect.y + 4.0, 18.0, 18.0), picture });
                }
                scene.target(rect, target);
                left += 26.0 + SPACING;
            }
        }
        Content::Buttons(buttons) => {
            let mut left = x;
            for button in buttons {
                let rect = Rect::new(left, top, button.width, BUTTON_HEIGHT);
                draw_button(scene, theme, rect, &button, model.hover == Some(button.target));
                scene.target(rect, button.target);
                left += button.width + SPACING;
            }
        }
    }
}

fn draw_button(scene: &mut Scene<BarTarget>, theme: &Theme, rect: Rect, button: &Button, hovered: bool) {
    button_shape_tinted(scene, theme, rect, &button.text, button.tint, button.icons, button.selected, button.marked, hovered);
}

/// A `BarButton` in `rect`: a pill that lights up when selected or hovered, its text in the middle and,
/// for something occupied that is not shown, a small mark at the bottom.
#[allow(clippy::too_many_arguments)]
pub fn button_shape<T: Clone>(
    scene: &mut Scene<T>,
    theme: &Theme,
    rect: Rect,
    text: &str,
    icons: bool,
    selected: bool,
    marked: bool,
    hovered: bool,
) {
    button_shape_tinted(scene, theme, rect, text, None, icons, selected, marked, hovered);
}

/// `button_shape` with the text in `tint` (instead of the theme's text color) while the button is not selected.
#[allow(clippy::too_many_arguments)]
pub fn button_shape_tinted<T: Clone>(
    scene: &mut Scene<T>,
    theme: &Theme,
    rect: Rect,
    text: &str,
    tint: Option<Color>,
    icons: bool,
    selected: bool,
    marked: bool,
    hovered: bool,
) {
    // The cyberdeck lays a wash of the accent under a selected button rather than the surface.
    if selected || hovered {
        let fill = if selected && theme.shape == Shape::Chamfer { theme.accent.with_alpha(SELECTED_WASH) } else { theme.surface };
        scene.push(Node::Rect { rect, radius: rect.h / 2.0, fill, border: None });
    }
    let label = Rect::new(rect.x + 6.0, rect.y, (rect.w - 12.0).max(0.0), rect.h);
    let color = if selected { theme.accent } else { tint.unwrap_or(theme.text) };
    let style = BUTTON_TEXT.icons(icons).bold(marked || selected);
    scene.push(Node::Label { rect: label, text: text.to_owned(), style, color, align: Align::Center });
    if marked && !selected {
        let mark = Rect::new(rect.x + (rect.w - 4.0) / 2.0, rect.bottom() - 2.0 - 3.0, 4.0, 3.0);
        scene.push(Node::Rect { rect: mark, radius: 1.0, fill: theme.accent, border: None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{markup::Span, scene::tests::Mono, theme::Palette};

    fn theme() -> Theme {
        let c = |v| Color::rgba(v, v, v, 255);
        Theme::new(Palette { background: c(10), surface: c(20), text: c(200), muted: c(150), accent: c(90), border: c(60) }, None)
    }

    fn model() -> BarModel {
        BarModel {
            width: 1280.0,
            workspaces: vec![Workspace { number: 1, occupied: true }, Workspace { number: 2, occupied: true }],
            active: Some(1),
            scratchpad_visible: false,
            scratchpad_occupied: false,
            media: None,
            clock: "Di. 20. Okt.  19:15".into(),
            capturing: false,
            tray: Vec::new(),
            control_icon: "󰒓".into(),
            notifications: 0,
            audio: None,
            open_panel: None,
            power_open: false,
            hover: None,
            language: Language::English,
        }
    }

    fn islands(scene: &Scene<BarTarget>) -> Vec<Rect> {
        scene
            .nodes
            .iter()
            .filter_map(|n| match n {
                Node::Rect { rect, radius, border: Some(_), .. } if *radius == ISLAND_HEIGHT / 2.0 => Some(*rect),
                _ => None,
            })
            .collect()
    }

    fn label(scene: &Scene<BarTarget>, target: BarTarget) -> String {
        let rect = scene.target_rect(&target).expect("target");
        scene
            .nodes
            .iter()
            .find_map(|n| match n {
                Node::Label { rect: r, text, .. } if rect.contains(r.x, r.y + 1.0) => Some(text.clone()),
                _ => None,
            })
            .expect("label")
    }

    #[test]
    fn islands_sit_at_the_edges_and_in_the_middle() {
        let scene = scene(&model(), &theme(), &mut Mono);
        let islands = islands(&scene);
        // Workspaces: two buttons and "+", 26 wide with 2 between, 4 of padding each side.
        assert_eq!(islands[0], Rect::new(8.0, 6.0, 3.0 * 26.0 + 2.0 * 2.0 + 8.0, 32.0));
        // The clock in the middle: 19 characters of 7 pixels, 16 of padding in the button, 8 in the island.
        let clock = 19.0 * 7.0 + 16.0 + 8.0;
        assert_eq!(islands[1], Rect::new((1280.0 - clock) / 2.0, 6.0, clock, 32.0));
        // Power at the right edge, status before it.
        let power = islands.last().unwrap();
        assert_eq!(power.right(), 1280.0 - 8.0);
        assert_eq!(islands[islands.len() - 2].right(), power.x - 8.0);
        assert_eq!(scene.target_at(8.0 + 4.0 + 26.0 + 2.0 + 1.0, 20.0), Some(BarTarget::Workspace(2)));
        assert_eq!(scene.target_at(8.0 + 4.0 + 26.0 + 1.0, 20.0), Some(BarTarget::Background));
        assert_eq!(scene.target_at(power.x + 10.0, 20.0), Some(BarTarget::Power));
    }

    #[test]
    fn the_cyberdeck_bar_keeps_its_text_plain_and_quiets_media_and_power() {
        let json = r##"{"version":1,"colors":{"primary":{"default":{"hex":"#8799ff"}},"secondary":{"default":{"hex":"#00a9fa"}},"tertiary":{"default":{"hex":"#c085ff"}},"error":{"default":{"hex":"#ff291a"}}}}"##;
        let c = |v| Color::rgba(v, v, v, 255);
        let normal = Theme::new(
            Palette { background: c(10), surface: c(20), text: c(200), muted: c(150), accent: c(90), border: c(60) },
            Some(json),
        );
        let deck = normal.clone().with_shape(Shape::Chamfer);
        let color_of = |theme: &Theme, starts: &str| {
            scene(&model(), theme, &mut Mono)
                .nodes
                .iter()
                .find_map(|node| match node {
                    Node::Label { text, color, .. } if text.starts_with(starts) => Some(*color),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no label {starts:?}"))
        };
        assert_eq!(color_of(&deck, "⏻"), deck.muted);
        assert_eq!(color_of(&deck, "Di."), deck.text);
        assert_eq!(color_of(&deck, "󰕾"), deck.text);
        // Recording is the one thing in red.
        let recording = scene(&BarModel { capturing: true, ..model() }, &deck, &mut Mono);
        assert!(
            recording.nodes.iter().any(|n| matches!(n, Node::Label { text, color, .. } if text.ends_with("Rec") && *color == deck.alert))
        );
        // The normal bar sets them all like the other text.
        assert_eq!(color_of(&normal, "⏻"), normal.text);
        assert_eq!(color_of(&normal, "Di."), normal.text);
    }

    /// Like `Mono`, but bold text is a fifth wider.
    struct BoldWider;

    impl Measure for BoldWider {
        fn width(&mut self, text: &str, style: TextStyle) -> f32 {
            Mono.width(text, style) * if style.bold { 1.2 } else { 1.0 }
        }
        fn line_height(&mut self, style: TextStyle) -> f32 {
            Mono.line_height(style)
        }
        fn paragraph_height(&mut self, text: &str, style: TextStyle, width: f32) -> f32 {
            Mono.paragraph_height(text, style, width)
        }
        fn rich_height(&mut self, spans: &[Span], style: TextStyle, width: f32, max_lines: usize) -> f32 {
            Mono.rich_height(spans, style, width, max_lines)
        }
    }

    #[test]
    fn the_cyberdeck_bar_has_three_islands_with_dividers_between_their_parts() {
        let model =
            BarModel { media: Some("Song".into()), capturing: true, tray: vec![TrayIcon { picture: None, attention: false }], ..model() };
        let count = |scene: &Scene<BarTarget>| {
            let islands = scene.nodes.iter().filter(|n| matches!(n, Node::Rect { radius, .. } if *radius == ISLAND_HEIGHT / 2.0)).count();
            let dividers =
                scene.nodes.iter().filter(|n| matches!(n, Node::Rect { rect, .. } if rect.w == 1.0 && rect.h == DIVIDER_HEIGHT)).count();
            (islands, dividers)
        };
        let deck = theme().with_shape(Shape::Chamfer);
        let joined = scene(&model, &deck, &mut Mono);
        // Workspaces; media | clock; recording | tray | status | power.
        assert_eq!(count(&joined), (3, 1 + 3));
        let separate = scene(&model, &theme(), &mut Mono);
        assert_eq!(count(&separate), (1 + 2 + 4, 0));
        // The joined right island still ends at the edge, and its parts keep their targets.
        let power = joined.target_rect(&BarTarget::Power).unwrap();
        assert_eq!(power.right(), 1280.0 - EDGE - 4.0);
        let clock = joined.target_rect(&BarTarget::Panel(Panel::Calendar)).unwrap();
        let media = joined.target_rect(&BarTarget::Panel(Panel::Media)).unwrap();
        assert_eq!(clock.x, media.right() + DIVIDER);
    }

    #[test]
    fn a_button_is_as_wide_as_its_bold_text_whether_selected_or_not() {
        // 19 characters of 7 pixels set bold, 16 of padding: opening the calendar does not widen the clock.
        let wide = |open_panel| {
            let scene = scene(&BarModel { open_panel, ..model() }, &theme(), &mut BoldWider);
            scene.target_rect(&BarTarget::Panel(Panel::Calendar)).expect("clock").w
        };
        assert_eq!(wide(None), (19.0_f32 * 7.0 * 1.2).ceil() + 16.0);
        assert_eq!(wide(Some(Panel::Calendar)), wide(None));
    }

    #[test]
    fn optional_islands_come_and_go() {
        let plain = islands(&scene(&model(), &theme(), &mut Mono)).len();
        let busy = BarModel { media: Some("Song".into()), capturing: true, scratchpad_occupied: true, ..model() };
        let scene = scene(&busy, &theme(), &mut Mono);
        assert_eq!(islands(&scene).len(), plain + 2);
        assert!(scene.target_rect(&BarTarget::Scratchpad).is_some());
        assert_eq!(label(&scene, BarTarget::Panel(Panel::Media)), "󰎆 Song");
        assert!(scene.nodes.iter().any(|n| matches!(n, Node::Label { text, .. } if text == "󰑊 Rec")));
    }

    #[test]
    fn status_texts_follow_the_model() {
        let texts = |model: BarModel| {
            let scene = scene(&model, &theme(), &mut Mono);
            (label(&scene, BarTarget::Panel(Panel::Notifications)), label(&scene, BarTarget::Panel(Panel::Audio)))
        };
        assert_eq!(texts(model()), ("󰂜".into(), "󰕾 —".into()));
        let audio = Some(Audio { volume: 0.8, muted: false });
        assert_eq!(texts(BarModel { notifications: 3, audio, ..model() }), ("󰂚 3".into(), "󰕾 80 %".into()));
        let audio = Some(Audio { volume: 0.8, muted: true });
        assert_eq!(texts(BarModel { audio, language: Language::German, ..model() }).1, "󰖁 Stumm");
    }

    #[test]
    fn the_cyberdeck_bar_numbers_workspaces_and_washes_the_selection() {
        let deck = theme().with_shape(Shape::Chamfer);
        let audio = Some(Audio { volume: 0.5, muted: false });
        let scene = scene(&BarModel { audio, ..model() }, &deck, &mut Mono);
        assert_eq!(label(&scene, BarTarget::Workspace(1)), "01");
        assert_eq!(label(&scene, BarTarget::Panel(Panel::Audio)), "󰕾 50 %");
        assert_eq!(label(&scene, BarTarget::Panel(Panel::Calendar)), "Di. 20. Okt.  19:15");
        // The selected workspace has a wash of the accent under its number in the accent.
        let first = scene.target_rect(&BarTarget::Workspace(1)).unwrap();
        let wash = deck.accent.with_alpha(SELECTED_WASH);
        assert!(scene.nodes.iter().any(|n| matches!(n, Node::Rect { rect, fill, .. } if *rect == first && *fill == wash)));
        assert!(scene.nodes.iter().any(|n| matches!(n, Node::Label { text, color, .. } if text == "01" && *color == deck.accent)));
        // The normal bar keeps its texts and lights the selection with the accent text on the surface.
        let plain = super::scene(&BarModel { audio, ..model() }, &theme(), &mut Mono);
        assert_eq!(label(&plain, BarTarget::Workspace(1)), "1");
        assert_eq!(label(&plain, BarTarget::Panel(Panel::Audio)), "󰕾 50 %");
        assert!(plain.nodes.iter().any(|n| matches!(n, Node::Label { text, color, .. } if text == "1" && *color == theme().accent)));
    }

    #[test]
    fn tray_icons_sit_left_of_the_status_island() {
        let picture = Picture::from_rgba(1, 1, &[1, 2, 3, 255]);
        let tray = vec![TrayIcon { picture: picture.clone(), attention: false }, TrayIcon { picture, attention: true }];
        let plain = islands(&scene(&model(), &theme(), &mut Mono));
        let scene = scene(&BarModel { tray, ..model() }, &theme(), &mut Mono);
        let with_tray = islands(&scene);
        assert_eq!(with_tray.len(), plain.len() + 1);
        let tray_island = with_tray[with_tray.len() - 3];
        assert_eq!(tray_island.w, 26.0 * 2.0 + 2.0 + 8.0);
        assert_eq!(tray_island.right(), with_tray[with_tray.len() - 2].x - 8.0);
        let second = scene.target_rect(&BarTarget::Tray(1)).unwrap();
        assert_eq!(second, Rect::new(tray_island.x + 4.0 + 26.0 + 2.0, 9.0, 26.0, 26.0));
        // The second needs attention: its ring.
        assert!(scene.nodes.iter().any(|n| matches!(n, Node::Rect { rect, border: Some((1.0, _)), .. } if *rect == second)));
    }

    #[test]
    fn the_control_icon_shows_bluetooth_and_the_night_light() {
        assert_eq!(control_icon(None, false), "󰒓");
        assert_eq!(control_icon(Some((false, 2)), false), "󰒓");
        assert_eq!(control_icon(Some((true, 0)), false), "󰂯");
        assert_eq!(control_icon(Some((true, 1)), true), "󰂱 󰖔");
        assert_eq!(control_icon(None, true), "󰖔");
        assert_eq!(scrolled_volume(0.8, 1.0), 0.85);
        assert_eq!(scrolled_volume(0.98, 1.0), 1.0);
        assert_eq!(scrolled_volume(0.02, -1.0), 0.0);
    }

    #[test]
    fn the_active_workspace_is_selected_and_occupied_ones_are_marked() {
        let scene = scene(&BarModel { active: Some(2), ..model() }, &theme(), &mut Mono);
        let first = scene.target_rect(&BarTarget::Workspace(1)).unwrap();
        let second = scene.target_rect(&BarTarget::Workspace(2)).unwrap();
        let mark =
            |r: Rect| scene.nodes.iter().any(|n| matches!(n, Node::Rect { rect, .. } if rect.w == 4.0 && r.contains(rect.x, rect.y)));
        let lit = |r: Rect| scene.nodes.iter().any(|n| matches!(n, Node::Rect { rect, .. } if *rect == r));
        assert!(mark(first) && !lit(first));
        assert!(!mark(second) && lit(second));
    }

    #[test]
    fn a_wider_bold_keeps_the_workspace_numbers_whole_and_the_buttons_in_place() {
        let deck = theme().with_shape(Shape::Chamfer);
        let closed = scene(&model(), &deck, &mut BoldWider);
        // "01" set bold is 16.8 wide; the label has the button's width less 12.
        for target in [BarTarget::Workspace(1), BarTarget::Workspace(2), BarTarget::NewWorkspace] {
            assert_eq!(closed.target_rect(&target).unwrap().w, 17.0 + 12.0);
        }
        // Opening a panel sets its button bold and moves none.
        let open = scene(&BarModel { open_panel: Some(Panel::Audio), ..model() }, &deck, &mut BoldWider);
        for target in [Panel::Control, Panel::Notifications, Panel::Audio].map(BarTarget::Panel).into_iter().chain([BarTarget::Power]) {
            assert_eq!(open.target_rect(&target), closed.target_rect(&target));
        }
    }
}
