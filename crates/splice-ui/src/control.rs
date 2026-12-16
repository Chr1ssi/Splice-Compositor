//! The command center's content, on three pages. The main page: a tile that switches Bluetooth, the night light
//! (off, on, following the sun), the ways to the other pages, the local IPv4 addresses (a click copies one) and the
//! way to the settings app. The Bluetooth page: the devices to connect, disconnect or pair, with a search for new
//! ones. The wallpaper page: the particles for the current wallpaper and how often it glitches.
use crate::{
    Align, Color, Measure, Node, Rect, Scene, TextStyle, Theme,
    bar::{BUTTON_HEIGHT, button_shape},
    i18n::Language,
    panel::{Content, PanelTarget},
    theme::{CARD_RADIUS, ROW_RADIUS},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceBusy {
    Pairing,
    Connecting,
    Disconnecting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceView {
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    pub busy: Option<DeviceBusy>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AdapterView {
    pub powered: bool,
    pub discovering: bool,
    /// As the command center lists them (see `splice_shell_protocol::Bluetooth::listed`).
    pub devices: Vec<DeviceView>,
}

/// The night light: off, warm all the time, or following the sun (`night_light.location`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NightLight {
    #[default]
    Off,
    On,
    Sun,
}

/// The command center's pages: the main one, and one each for the Bluetooth devices and the wallpaper's effects,
/// so the main page stays short.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlPage {
    #[default]
    Main,
    Bluetooth,
    Wallpaper,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlModel {
    pub page: ControlPage,
    pub adapter: Option<AdapterView>,
    pub night_light: NightLight,
    /// Following the sun can be chosen (`night_light.location` is set).
    pub night_light_sun: bool,
    /// The current wallpaper's particles, by their button: 0 none, 1 dust, 2 rain, 3 snow. Without a wallpaper
    /// picture there is nothing to choose and no wallpaper page.
    pub particles: Option<usize>,
    /// The glitch level, by its button: 0 off, 1 rare, 2 medium, 3 often.
    pub glitch: usize,
    /// Device and address.
    pub addresses: Vec<(String, String)>,
    /// The address just copied (it says so for a moment).
    pub copied: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlTarget {
    Bluetooth,
    /// Choose this night light.
    NightLight(NightLight),
    /// Open this page.
    Page(ControlPage),
    /// Back to the main page.
    Back,
    /// Choose the particles of this button (as in `ControlModel::particles`) for the current wallpaper.
    Particles(usize),
    /// Choose the glitch level of this button (as in `ControlModel::glitch`).
    Glitch(usize),
    /// Copy the address at this index.
    Address(usize),
    Search,
    /// The row of the device at this index (it lights up under the pointer).
    DeviceRow(usize),
    /// Its button: disconnect, connect or pair.
    Device(usize),
    /// Open the settings app.
    Settings,
}

const SECTION_SPACING: f32 = 16.0;
const SPACING: f32 = 6.0;
const TEXT: TextStyle = TextStyle::new(14.0);
const TILE_HEIGHT: f32 = 68.0;
/// Rows sit inside their card, this far from its edges.
const CARD_PADDING: f32 = 6.0;
const ADDRESS_ROW: f32 = 38.0;
const DEVICE_ROW: f32 = 54.0;
/// A row that leads to a page or the settings app.
const NAV_ROW: f32 = 44.0;
const BACK_ROW: f32 = 36.0;
/// Space left of a row's text.
const ROW_INSET: f32 = 12.0;

/// What a device's second line says.
fn device_status(device: &DeviceView, language: Language) -> String {
    let tr = |text| language.tr(text).to_owned();
    match device.busy {
        Some(DeviceBusy::Pairing) => tr("Koppeln …"),
        Some(DeviceBusy::Connecting) => tr("Verbinden …"),
        Some(DeviceBusy::Disconnecting) => tr("Trennen …"),
        None if device.connected => match device.battery {
            Some(battery) => language.trf("Verbunden · %1 %", &[&battery.to_string()]),
            None => tr("Verbunden"),
        },
        None if device.paired => tr("Gekoppelt"),
        None => tr("Neu"),
    }
}

fn label(content: &mut Content, rect: Rect, text: String, style: TextStyle, color: Color, align: Align) {
    content.push(Node::Label { rect, text, style, color, align });
}

fn button(content: &mut Content, theme: &Theme, rect: Rect, text: &str, enabled: bool, target: PanelTarget, hover: Option<&PanelTarget>) {
    let mut scene: Scene<()> = Scene::new(rect.w, 0.0);
    button_shape(&mut scene, theme, rect, text, false, false, false, enabled && hover == Some(&target));
    let fade = if enabled { 1.0 } else { 0.45 };
    content.nodes.extend(scene.nodes.into_iter().map(|node| node.faded(fade)));
    if enabled {
        content.target(rect, target);
    }
}

/// A row of buttons (name, whether it can be chosen) at `y` across `width`, the `current` one marked; returns its
/// height.
#[allow(clippy::too_many_arguments)]
fn segments(
    content: &mut Content,
    theme: &Theme,
    y: f32,
    width: f32,
    buttons: &[(&str, bool)],
    current: usize,
    target: impl Fn(usize) -> ControlTarget,
    hover: Option<&PanelTarget>,
) -> f32 {
    let button_w = (width - (buttons.len() - 1) as f32 * SPACING) / buttons.len() as f32;
    for (index, &(name, enabled)) in buttons.iter().enumerate() {
        let rect = Rect::new(index as f32 * (button_w + SPACING), y, button_w, BUTTON_HEIGHT);
        let target = PanelTarget::Control(target(index));
        let mut scene: Scene<()> = Scene::new(rect.w, 0.0);
        button_shape(&mut scene, theme, rect, name, false, index == current, false, enabled && hover == Some(&target));
        let fade = if enabled { 1.0 } else { 0.45 };
        content.nodes.extend(scene.nodes.into_iter().map(|node| node.faded(fade)));
        if enabled {
            content.target(rect, target);
        }
    }
    BUTTON_HEIGHT
}

/// The night lights of the main page's buttons, in their order.
const NIGHT_LIGHTS: [NightLight; 3] = [NightLight::Off, NightLight::On, NightLight::Sun];

/// A row that leads somewhere (a page, the settings app): icon, text, what is there now (right), a chevron.
#[allow(clippy::too_many_arguments)]
fn nav_row(
    content: &mut Content,
    theme: &Theme,
    measure: &mut impl Measure,
    rect: Rect,
    icon: &str,
    text: &str,
    detail: Option<String>,
    target: ControlTarget,
    hover: Option<&PanelTarget>,
) {
    if hover == Some(&PanelTarget::Control(target)) {
        content.push(Node::Rect { rect, radius: ROW_RADIUS, fill: theme.surface, border: None });
    }
    // Icons differ in width: a column of their size keeps the texts of all rows in line.
    let icon_style = TextStyle::new(18.0).icons(true);
    label(content, Rect::new(rect.x + ROW_INSET, rect.y, 18.0, rect.h), icon.into(), icon_style, theme.accent, Align::Center);
    let text_x = rect.x + ROW_INSET + 18.0 + 12.0;
    let chevron_x = rect.right() - ROW_INSET - 18.0;
    let mut text_right = chevron_x - 8.0;
    if let Some(detail) = detail {
        // The detail gives way to the row's own text.
        let text_w = measure.width(text, TEXT).ceil();
        let detail_w = measure.width(&detail, TEXT).ceil().min(text_right - text_x - text_w - 8.0).max(0.0);
        label(content, Rect::new(text_right - detail_w, rect.y, detail_w, rect.h), detail, TEXT, theme.muted, Align::Left);
        text_right -= detail_w + 8.0;
    }
    label(content, Rect::new(text_x, rect.y, (text_right - text_x).max(0.0), rect.h), text.into(), TEXT, theme.text, Align::Left);
    label(content, Rect::new(chevron_x, rect.y, 18.0, rect.h), "󰅂".into(), icon_style, theme.muted, Align::Center);
    content.target(rect, PanelTarget::Control(target));
}

/// The top of a page: the way back to the main page, with the page's name; returns its height.
fn back_row(content: &mut Content, theme: &Theme, measure: &mut impl Measure, width: f32, name: &str, hover: Option<&PanelTarget>) -> f32 {
    let rect = Rect::new(0.0, 0.0, width, BACK_ROW);
    if hover == Some(&PanelTarget::Control(ControlTarget::Back)) {
        content.push(Node::Rect { rect, radius: ROW_RADIUS, fill: theme.surface, border: None });
    }
    let icon_style = TextStyle::new(18.0).icons(true);
    let icon = "󰅁";
    let icon_w = measure.width(icon, icon_style).ceil();
    label(content, Rect::new(4.0, 0.0, icon_w, BACK_ROW), icon.into(), icon_style, theme.accent, Align::Left);
    let text_x = 4.0 + icon_w + 8.0;
    label(content, Rect::new(text_x, 0.0, (width - text_x).max(0.0), BACK_ROW), name.into(), TEXT.bold(true), theme.text, Align::Left);
    content.target(rect, PanelTarget::Control(ControlTarget::Back));
    BACK_ROW
}

pub fn content(
    model: &ControlModel,
    hover: Option<&PanelTarget>,
    theme: &Theme,
    measure: &mut impl Measure,
    width: f32,
    language: Language,
) -> Content {
    let mut content = Content::default();
    let height = match model.page {
        ControlPage::Main => main_page(&mut content, model, hover, theme, measure, width, language),
        ControlPage::Bluetooth => bluetooth_page(&mut content, model, hover, theme, measure, width, language),
        ControlPage::Wallpaper => wallpaper_page(&mut content, model, hover, theme, measure, width, language),
    };
    content.height = height;
    content
}

fn particle_names(language: Language) -> [&'static str; 4] {
    let tr = |text| language.tr(text);
    [tr("Aus"), tr("Staub"), tr("Regen"), tr("Schnee")]
}

fn glitch_names(language: Language) -> [&'static str; 4] {
    let tr = |text| language.tr(text);
    [tr("Aus"), tr("Selten"), tr("Mittel"), tr("Oft")]
}

/// The tiles, the ways to the other pages, the network and the settings app; returns the height.
fn main_page(
    content: &mut Content,
    model: &ControlModel,
    hover: Option<&PanelTarget>,
    theme: &Theme,
    measure: &mut impl Measure,
    width: f32,
    language: Language,
) -> f32 {
    let tr = |text| language.tr(text);
    let hovered = |target: ControlTarget| hover == Some(&PanelTarget::Control(target));

    // The tiles.
    let bluetooth_on = model.adapter.as_ref().is_some_and(|a| a.powered);
    let connected = model.adapter.as_ref().map_or(0, |a| a.devices.iter().filter(|d| d.connected).count());
    let bluetooth_icon = match (bluetooth_on, connected) {
        (false, _) => "󰂲",
        (true, 0) => "󰂯",
        (true, _) => "󰂱",
    };
    let bluetooth_detail = match &model.adapter {
        None => tr("Kein Adapter").to_owned(),
        Some(a) if !a.powered => tr("Aus").to_owned(),
        Some(_) if connected > 0 => language.trf("%1 verbunden", &[&connected.to_string()]),
        Some(_) => tr("An").to_owned(),
    };
    let tiles = [(bluetooth_icon, "Bluetooth", bluetooth_detail.clone(), bluetooth_on, model.adapter.is_some(), ControlTarget::Bluetooth)];
    let tile_width = (width - 10.0 * (tiles.len() - 1) as f32) / tiles.len() as f32;
    for (index, (icon, title, detail, active, available, target)) in tiles.into_iter().enumerate() {
        let rect = Rect::new(index as f32 * (tile_width + 10.0), 0.0, tile_width, TILE_HEIGHT);
        let fill = if active {
            theme.accent
        } else if hovered(target) && available {
            theme.surface
        } else {
            theme.glass_surface()
        };
        let mut nodes = vec![Node::Rect { rect, radius: CARD_RADIUS, fill, border: None }];
        let (icon_style, title_style, detail_style) =
            (TextStyle::new(24.0).icons(true), TextStyle::new(14.0).bold(true), TextStyle::new(12.0));
        let (icon_h, title_h, detail_h) =
            (measure.line_height(icon_style), measure.line_height(title_style), measure.line_height(detail_style));
        let column_h = title_h + 2.0 + detail_h;
        let row_h = icon_h.max(column_h);
        let top = rect.y + (rect.h - row_h) / 2.0;
        let icon_w = measure.width(icon, icon_style).ceil();
        let on = |base: Color| if active { theme.background } else { base };
        let icon_rect = Rect::new(rect.x + 16.0, top + (row_h - icon_h) / 2.0, icon_w, icon_h);
        nodes.push(Node::Label { rect: icon_rect, text: icon.into(), style: icon_style, color: on(theme.accent), align: Align::Left });
        let left = icon_rect.right() + 12.0;
        let column_top = top + (row_h - column_h) / 2.0;
        let text_w = (rect.right() - left - 8.0).max(0.0);
        nodes.push(Node::Label {
            rect: Rect::new(left, column_top, text_w, title_h),
            text: title.into(),
            style: title_style,
            color: on(theme.text),
            align: Align::Left,
        });
        let detail_rect = Rect::new(left, column_top + title_h + 2.0, text_w, detail_h);
        nodes.push(Node::Label {
            rect: detail_rect,
            text: detail,
            style: detail_style,
            color: if active { theme.background.faded(0.75) } else { theme.muted },
            align: Align::Left,
        });
        let fade = if available { 1.0 } else { 0.45 };
        content.nodes.extend(nodes.into_iter().map(|node| node.faded(fade)));
        if available {
            content.target(rect, PanelTarget::Control(target));
        }
    }
    let mut y = TILE_HEIGHT + SECTION_SPACING;

    // The night light: a button per mode, following the sun only with a location.
    y += content.heading(theme, measure, y, width, tr("Nachtlicht")) + SPACING;
    let buttons = [(tr("Aus"), true), (tr("An"), true), (tr("Sonnenstand"), model.night_light_sun)];
    let current = NIGHT_LIGHTS.iter().position(|&mode| mode == model.night_light).unwrap_or(0);
    y += segments(content, theme, y, width, &buttons, current, |index| ControlTarget::NightLight(NIGHT_LIGHTS[index]), hover);
    y += SECTION_SPACING;

    // The ways to the other pages: Bluetooth's devices with an adapter, the wallpaper with a picture.
    let mut rows = Vec::new();
    if model.adapter.is_some() {
        rows.push(("󰂯", tr("Geräte"), bluetooth_detail, ControlPage::Bluetooth));
    }
    if let Some(particles) = model.particles {
        let glitch = glitch_names(language)[model.glitch].to_lowercase();
        rows.push(("󰸉", "Wallpaper", format!("{} · Glitch {glitch}", particle_names(language)[particles]), ControlPage::Wallpaper));
    }
    if !rows.is_empty() {
        let card = Rect::new(0.0, y, width, 2.0 * CARD_PADDING + rows.len() as f32 * NAV_ROW);
        content.card(card, theme.glass_surface());
        for (index, (icon, text, detail, page)) in rows.into_iter().enumerate() {
            let rect = Rect::new(CARD_PADDING, y + CARD_PADDING + index as f32 * NAV_ROW, width - 2.0 * CARD_PADDING, NAV_ROW);
            nav_row(content, theme, measure, rect, icon, text, Some(detail), ControlTarget::Page(page), hover);
        }
        y = card.bottom() + SECTION_SPACING;
    }

    // The network: one card, a row per address.
    y += content.heading(theme, measure, y, width, tr("Netzwerk")) + SPACING;
    if model.addresses.is_empty() {
        let height = measure.line_height(TEXT);
        label(content, Rect::new(0.0, y, width, height), tr("Keine Verbindung").into(), TEXT, theme.muted, Align::Left);
        y += height;
    } else {
        let card = Rect::new(0.0, y, width, 2.0 * CARD_PADDING + model.addresses.len() as f32 * ADDRESS_ROW);
        content.card(card, theme.glass_surface());
        for (index, (device, address)) in model.addresses.iter().enumerate() {
            let rect = Rect::new(CARD_PADDING, y + CARD_PADDING + index as f32 * ADDRESS_ROW, width - 2.0 * CARD_PADDING, ADDRESS_ROW);
            let target = ControlTarget::Address(index);
            if hovered(target) {
                content.push(Node::Rect { rect, radius: ROW_RADIUS, fill: theme.surface, border: None });
            }
            label(content, Rect::new(rect.x + ROW_INSET, rect.y, rect.w / 2.0, rect.h), device.clone(), TEXT, theme.muted, Align::Left);
            let shown = if model.copied.as_ref() == Some(address) { tr("Kopiert").to_owned() } else { address.clone() };
            let shown_w = measure.width(&shown, TEXT).ceil();
            let color = if model.copied.as_ref() == Some(address) { theme.accent } else { theme.text };
            label(content, Rect::new(rect.right() - ROW_INSET - shown_w, rect.y, shown_w, rect.h), shown, TEXT, color, Align::Left);
            content.target(rect, PanelTarget::Control(target));
        }
        y = card.bottom();
    }
    y += SECTION_SPACING;

    // The way to the settings app.
    let card = Rect::new(0.0, y, width, 2.0 * CARD_PADDING + NAV_ROW);
    content.card(card, theme.glass_surface());
    nav_row(content, theme, measure, card.inset(CARD_PADDING), "󰒓", tr("Einstellungen"), None, ControlTarget::Settings, hover);
    card.bottom()
}

/// The Bluetooth devices to connect, disconnect or pair, with the search for new ones; returns the height.
fn bluetooth_page(
    content: &mut Content,
    model: &ControlModel,
    hover: Option<&PanelTarget>,
    theme: &Theme,
    measure: &mut impl Measure,
    width: f32,
    language: Language,
) -> f32 {
    let tr = |text| language.tr(text);
    let hovered = |target: ControlTarget| hover == Some(&PanelTarget::Control(target));
    let mut y = back_row(content, theme, measure, width, "Bluetooth", hover) + SPACING;
    let Some(adapter) = &model.adapter else {
        let height = measure.line_height(TEXT);
        label(content, Rect::new(0.0, y, width, height), tr("Kein Adapter").into(), TEXT, theme.muted, Align::Left);
        return y + height;
    };
    // The devices, with the search beside the title.
    let heading_top = y + (BUTTON_HEIGHT - measure.line_height(crate::panel::heading_style(theme))) / 2.0;
    let heading_h = content.heading(theme, measure, heading_top, width, tr("Geräte"));
    if adapter.powered {
        let text = if adapter.discovering { format!("󰓛 {}", tr("Suche beenden")) } else { format!("󰍉 {}", tr("Suchen")) };
        let search_w = measure.width(&text, TEXT).ceil() + 16.0;
        button(
            content,
            theme,
            Rect::new(width - search_w, y, search_w, BUTTON_HEIGHT),
            &text,
            true,
            PanelTarget::Control(ControlTarget::Search),
            hover,
        );
    }
    y += BUTTON_HEIGHT.max(heading_h) + SPACING;
    let note = if !adapter.powered {
        Some(tr("Bluetooth ist aus"))
    } else if adapter.devices.is_empty() {
        Some(if adapter.discovering { tr("Suche läuft …") } else { tr("Keine gekoppelten Geräte") })
    } else {
        None
    };
    if let Some(note) = note {
        let height = measure.line_height(TEXT);
        label(content, Rect::new(0.0, y, width, height), note.into(), TEXT, theme.muted, Align::Left);
        y += height + SECTION_SPACING;
    }
    let listed = if adapter.powered { adapter.devices.as_slice() } else { &[] };
    if !listed.is_empty() {
        let card = Rect::new(0.0, y, width, 2.0 * CARD_PADDING + listed.len() as f32 * DEVICE_ROW);
        content.card(card, theme.glass_surface());
        for (index, device) in listed.iter().enumerate() {
            let rect = Rect::new(CARD_PADDING, y + CARD_PADDING + index as f32 * DEVICE_ROW, width - 2.0 * CARD_PADDING, DEVICE_ROW);
            let row = ControlTarget::DeviceRow(index);
            let action = ControlTarget::Device(index);
            let fill = if hovered(row) || hovered(action) {
                Some(theme.surface)
            } else if device.connected {
                Some(theme.accent.with_alpha(0.16))
            } else {
                None
            };
            if let Some(fill) = fill {
                content.push(Node::Rect { rect, radius: ROW_RADIUS, fill, border: None });
            }
            content.target(rect, PanelTarget::Control(row));
            let text = if device.connected {
                tr("Trennen")
            } else if device.paired {
                tr("Verbinden")
            } else {
                tr("Koppeln")
            };
            let action_w = measure.width(text, TEXT).ceil() + 16.0;
            let column_w = (rect.w - action_w - 2.0 * ROW_INSET).max(0.0);
            let (name_style, status_style) = (TEXT.bold(device.connected), TextStyle::new(12.0));
            let (name_h, status_h) = (measure.line_height(name_style), measure.line_height(status_style));
            let top = rect.y + (rect.h - name_h - 2.0 - status_h) / 2.0;
            label(content, Rect::new(rect.x + ROW_INSET, top, column_w, name_h), device.name.clone(), name_style, theme.text, Align::Left);
            let status = device_status(device, language);
            label(
                content,
                Rect::new(rect.x + ROW_INSET, top + name_h + 2.0, column_w, status_h),
                status,
                status_style,
                theme.muted,
                Align::Left,
            );
            let action_rect =
                Rect::new(rect.right() - ROW_INSET + 4.0 - action_w, rect.y + (rect.h - BUTTON_HEIGHT) / 2.0, action_w, BUTTON_HEIGHT);
            button(content, theme, action_rect, text, device.busy != Some(DeviceBusy::Pairing), PanelTarget::Control(action), hover);
        }
        y = card.bottom() + SECTION_SPACING;
    }
    y
}

/// The particles for the current wallpaper and how often glitches come; returns the height.
fn wallpaper_page(
    content: &mut Content,
    model: &ControlModel,
    hover: Option<&PanelTarget>,
    theme: &Theme,
    measure: &mut impl Measure,
    width: f32,
    language: Language,
) -> f32 {
    let tr = |text| language.tr(text);
    let mut y = back_row(content, theme, measure, width, "Wallpaper", hover) + SPACING;
    if let Some(particles) = model.particles {
        y += content.heading(theme, measure, y, width, tr("Partikel für dieses Wallpaper")) + SPACING;
        let buttons = particle_names(language).map(|name| (name, true));
        y += segments(content, theme, y, width, &buttons, particles, ControlTarget::Particles, hover);
        y += SECTION_SPACING;
    }
    y += content.heading(theme, measure, y, width, "Glitch") + SPACING;
    let buttons = glitch_names(language).map(|name| (name, true));
    y + segments(content, theme, y, width, &buttons, model.glitch, ControlTarget::Glitch, hover)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene::tests::Mono, theme::Palette};

    fn theme() -> Theme {
        let c = |v| Color::rgba(v, v, v, 255);
        Theme::new(Palette { background: c(10), surface: c(20), text: c(200), muted: c(150), accent: c(90), border: c(60) }, None)
    }

    fn texts(content: &Content) -> Vec<String> {
        content
            .nodes
            .iter()
            .filter_map(|n| match n {
                Node::Label { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn has(content: &Content, target: ControlTarget) -> bool {
        content.targets.iter().any(|(_, t)| *t == PanelTarget::Control(target))
    }

    #[test]
    fn without_bluetooth_the_tile_is_disabled() {
        let content = content(&ControlModel::default(), None, &theme(), &mut Mono, 360.0, Language::German);
        let texts = texts(&content);
        assert!(texts.contains(&"Kein Adapter".into()) && texts.contains(&"Keine Verbindung".into()), "{texts:?}");
        assert!(!has(&content, ControlTarget::Bluetooth) && has(&content, ControlTarget::NightLight(NightLight::On)));
        assert!(!texts.contains(&"Geräte".into()));
        // Without a location there is no following the sun.
        assert!(!has(&content, ControlTarget::NightLight(NightLight::Sun)));
    }

    #[test]
    fn devices_say_what_they_do_and_pairing_waits() {
        let device = |name: &str, connected, paired, busy| DeviceView { name: name.into(), paired, connected, battery: Some(80), busy };
        let model = ControlModel {
            adapter: Some(AdapterView {
                powered: true,
                discovering: true,
                devices: vec![device("Kopfhörer", true, true, None), device("Lautsprecher", false, false, Some(DeviceBusy::Pairing))],
            }),
            night_light: NightLight::Sun,
            night_light_sun: true,
            addresses: vec![("eno1".into(), "192.168.1.23".into())],
            copied: Some("192.168.1.23".into()),
            ..ControlModel::default()
        };
        // The main page: the tiles, the way to the devices, the addresses.
        let main = content(&model, None, &theme(), &mut Mono, 360.0, Language::German);
        let texts_main = texts(&main);
        for text in ["󰂱", "1 verbunden", "Kopiert", "Geräte", "Sonnenstand"] {
            assert!(texts_main.contains(&text.to_owned()), "{text} missing in {texts_main:?}");
        }
        assert!(has(&main, ControlTarget::Address(0)) && has(&main, ControlTarget::Page(ControlPage::Bluetooth)));
        assert!(!has(&main, ControlTarget::Search) && !has(&main, ControlTarget::Device(0)));
        // The Bluetooth page: the devices and the search.
        let page = content(&ControlModel { page: ControlPage::Bluetooth, ..model }, None, &theme(), &mut Mono, 360.0, Language::German);
        let texts_page = texts(&page);
        for text in ["Bluetooth", "󰓛 Suche beenden", "Verbunden · 80 %", "Trennen", "Koppeln …", "Koppeln"] {
            assert!(texts_page.contains(&text.to_owned()), "{text} missing in {texts_page:?}");
        }
        assert!(has(&page, ControlTarget::Device(0)) && !has(&page, ControlTarget::Device(1)), "pairing disables the button");
        assert!(has(&page, ControlTarget::Search) && has(&page, ControlTarget::Back) && !has(&page, ControlTarget::Address(0)));
    }

    #[test]
    fn the_night_light_is_a_row_of_three_with_the_mode_marked() {
        let model = ControlModel { night_light: NightLight::Sun, night_light_sun: true, ..ControlModel::default() };
        let content = content(&model, None, &theme(), &mut Mono, 360.0, Language::English);
        let rects: Vec<Rect> = NIGHT_LIGHTS
            .iter()
            .map(|&mode| content.targets.iter().find(|(_, t)| *t == PanelTarget::Control(ControlTarget::NightLight(mode))).unwrap().0)
            .collect();
        assert!(rects.iter().all(|r| r.y == rects[0].y && r.y >= TILE_HEIGHT) && rects[2].right() <= 360.0 + 0.01, "{rects:?}");
        // The marked one is bold in the accent color.
        let marked = content.nodes.iter().find_map(|n| match n {
            Node::Label { text, style, .. } if style.bold && ["Off", "On", "By the sun"].contains(&text.as_str()) => Some(text.clone()),
            _ => None,
        });
        assert_eq!(marked.as_deref(), Some("By the sun"));
    }

    #[test]
    fn the_wallpaper_page_is_there_only_with_a_picture() {
        let without = content(&ControlModel::default(), None, &theme(), &mut Mono, 360.0, Language::German);
        assert!(!has(&without, ControlTarget::Page(ControlPage::Wallpaper)));
        let model = ControlModel { particles: Some(2), glitch: 3, ..ControlModel::default() };
        let main = content(&model, None, &theme(), &mut Mono, 360.0, Language::English);
        assert!(has(&main, ControlTarget::Page(ControlPage::Wallpaper)) && !has(&main, ControlTarget::Particles(0)));
        assert!(texts(&main).contains(&"Rain · Glitch often".into()), "{:?}", texts(&main));
        let page = content(&ControlModel { page: ControlPage::Wallpaper, ..model }, None, &theme(), &mut Mono, 360.0, Language::English);
        let texts = texts(&page);
        for text in ["Wallpaper", "Particles for this wallpaper", "Glitch", "Off", "Dust", "Rain", "Snow", "Rare", "Medium", "Often"] {
            assert!(texts.contains(&text.to_owned()), "{text} missing in {texts:?}");
        }
        // Each choice is one row of four buttons within the width.
        for target in [ControlTarget::Particles as fn(usize) -> ControlTarget, ControlTarget::Glitch] {
            let rects: Vec<Rect> =
                (0..4).map(|index| page.targets.iter().find(|(_, t)| *t == PanelTarget::Control(target(index))).unwrap().0).collect();
            assert!(rects.iter().all(|r| r.y == rects[0].y) && rects[3].right() <= 360.0 + 0.01, "{rects:?}");
        }
        assert!(has(&page, ControlTarget::Back) && !has(&page, ControlTarget::Settings));
    }

    #[test]
    fn the_way_to_the_settings_is_the_last_row_with_or_without_bluetooth() {
        let with = ControlModel {
            adapter: Some(AdapterView { powered: true, discovering: false, devices: Vec::new() }),
            ..ControlModel::default()
        };
        for model in [ControlModel::default(), with] {
            let content = content(&model, None, &theme(), &mut Mono, 360.0, Language::English);
            assert!(texts(&content).contains(&"Settings".into()));
            let (rect, target) = content.targets.last().unwrap();
            assert_eq!(*target, PanelTarget::Control(ControlTarget::Settings));
            assert!(rect.bottom() < content.height && rect.w > 300.0, "{rect:?} in {}", content.height);
        }
    }

    #[test]
    fn switched_off_bluetooth_hides_the_devices_and_the_search() {
        let model = ControlModel {
            adapter: Some(AdapterView {
                powered: false,
                discovering: false,
                devices: vec![DeviceView { name: "x".into(), paired: true, connected: false, battery: None, busy: None }],
            }),
            ..ControlModel::default()
        };
        let main = content(&model, None, &theme(), &mut Mono, 360.0, Language::English);
        assert!(texts(&main).contains(&"Off".into()), "{:?}", texts(&main));
        let page = content(&ControlModel { page: ControlPage::Bluetooth, ..model }, None, &theme(), &mut Mono, 360.0, Language::English);
        assert!(texts(&page).contains(&"Bluetooth is off".into()), "{:?}", texts(&page));
        assert!(!has(&page, ControlTarget::Search) && !has(&page, ControlTarget::Device(0)));
    }
}
