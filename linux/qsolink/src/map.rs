//! The map pane: located links and repeaters on OpenStreetMap tiles, with a summary of
//! whatever is in view underneath.

use crate::store::{distance_m, format_distance};
use echolink_core::directory::{Kind, Station, Status};
use echolink_core::linkstatus::{LinkInfo, BAND_ORDER};
use gtk::glib;
use gtk::prelude::*;
use shumate::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// A station that is online and has a known position.
#[derive(Clone)]
pub struct Mapped {
    pub station: Station,
    pub link: LinkInfo,
}

/// Pins closer together than about this many pixels are drawn as one numbered cluster.
const CELL: f64 = 64.0;

/// Pins are kept this far past the edge of the map, so one does not vanish while half of it
/// still shows.
const MARGIN: f64 = 48.0;

/// Where a position falls on a grid fixed to the map (not the screen) at a whole zoom level.
/// Clusters made this way hold together while the map is dragged.
fn grid_cell(lat: f64, lon: f64, zoom: f64) -> (i64, i64) {
    let world = 256.0 * 2f64.powf(zoom.round());
    let x = (lon + 180.0) / 360.0 * world;
    let phi = lat.clamp(-85.0, 85.0).to_radians();
    let y = (1.0 - (phi.tan() + 1.0 / phi.cos()).ln() / std::f64::consts::PI) / 2.0 * world;
    ((x / CELL).floor() as i64, (y / CELL).floor() as i64)
}

/// What the pin layer is showing: which stations, grouped how, and which is selected.
type Drawn = (u64, Option<String>, Vec<((i64, i64), Vec<usize>)>);

pub struct MapPane {
    pub root: gtk::Box,
    simple: shumate::SimpleMap,
    viewport: shumate::Viewport,
    pins: shumate::MarkerLayer,
    home_layer: shumate::MarkerLayer,
    banner: gtk::Label,
    summary: gtk::Box,
    figures: [gtk::Label; 4],
    bands: gtk::Box,
    nearest: gtk::Box,
    items: RefCell<Vec<Mapped>>,
    home: Cell<Option<(f64, f64)>>,
    selected: RefCell<Option<String>>,
    centered: Cell<bool>,
    pending: Cell<bool>,
    /// Counts changes to `items`, so a redraw can tell whether its pins are still right.
    version: Cell<u64>,
    drawn_pins: RefCell<Option<Drawn>>,
    drawn_summary: RefCell<Option<(u64, Vec<usize>)>>,
    on_select: RefCell<Option<Box<dyn Fn(String)>>>,
}

fn figure(caption: &str) -> (gtk::Box, gtk::Label) {
    let value = gtk::Label::builder().label("0").xalign(0.0).css_classes(["title-2", "numeric"]).build();
    let label = gtk::Label::builder().label(caption).xalign(0.0).css_classes(["caption", "dim-label"]).build();
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
    col.append(&value);
    col.append(&label);
    (col, value)
}

impl MapPane {
    pub fn new() -> Rc<MapPane> {
        let simple = shumate::SimpleMap::new();
        let registry = shumate::MapSourceRegistry::with_defaults();
        if let Some(source) = registry.by_id(shumate::MAP_SOURCE_OSM_MAPNIK) {
            simple.set_map_source(Some(&source));
        }
        simple.set_vexpand(true);
        let viewport = simple.viewport().expect("map has a viewport");
        let pins = shumate::MarkerLayer::new(&viewport);
        let home_layer = shumate::MarkerLayer::new(&viewport);
        simple.add_overlay_layer(&home_layer);
        simple.add_overlay_layer(&pins);
        viewport.set_zoom_level(2.0);

        let banner = gtk::Label::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Start)
            .margin_top(8)
            .visible(false)
            .css_classes(["osd", "map-banner"])
            .build();
        let toggle = gtk::ToggleButton::builder()
            .icon_name("view-list-bullet-symbolic")
            .tooltip_text("Show or hide the summary")
            .active(true)
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(8)
            .margin_bottom(28)
            .css_classes(["osd", "circular"])
            .build();
        // The map sits on a blank layer that is only there to say when the size changes. It is
        // underneath, so it never gets in the way of clicks.
        let sizer = gtk::DrawingArea::builder().vexpand(true).hexpand(true).build();
        let overlay = gtk::Overlay::builder().child(&sizer).vexpand(true).build();
        overlay.add_overlay(&simple);
        overlay.add_overlay(&banner);
        overlay.add_overlay(&toggle);

        // Summary: four headline figures, then bands and nearest side by side.
        let summary = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(12)
            .build();
        let row = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).build();
        let mut values = Vec::new();
        for caption in ["in view", "repeaters", "links", "busy now"] {
            let (col, value) = figure(caption);
            row.append(&col);
            values.push(value);
        }
        values[3].add_css_class("busy-figure");
        summary.append(&row);
        let detail = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(16).homogeneous(true).build();
        let bands = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).build();
        let nearest = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(1).build();
        detail.append(&bands);
        detail.append(&nearest);
        summary.append(&detail);
        toggle.bind_property("active", &summary, "visible").sync_create().build();

        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        root.append(&overlay);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&summary);

        let pane = Rc::new(MapPane {
            root,
            simple,
            viewport,
            pins,
            home_layer,
            banner,
            summary,
            figures: values.try_into().ok().expect("four figures"),
            bands,
            nearest,
            items: RefCell::new(Vec::new()),
            home: Cell::new(None),
            selected: RefCell::new(None),
            centered: Cell::new(false),
            pending: Cell::new(false),
            version: Cell::new(0),
            drawn_pins: RefCell::new(None),
            drawn_summary: RefCell::new(None),
            on_select: RefCell::new(None),
        });

        // Redraw pins and the summary whenever the view moves.
        for property in ["latitude", "longitude", "zoom-level"] {
            let weak = Rc::downgrade(&pane);
            pane.viewport.connect_notify_local(Some(property), move |_, _| {
                if let Some(p) = weak.upgrade() {
                    p.schedule();
                }
            });
        }
        let weak = Rc::downgrade(&pane);
        pane.simple.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.schedule();
            }
        });
        // The first size arrives after the map is shown, so this is also what draws the first pins.
        let weak = Rc::downgrade(&pane);
        sizer.connect_resize(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                p.schedule();
            }
        });
        pane
    }

    pub fn connect_select(&self, f: impl Fn(String) + 'static) {
        *self.on_select.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_banner(&self, text: Option<&str>) {
        self.banner.set_visible(text.is_some());
        self.banner.set_label(text.unwrap_or(""));
    }

    pub fn set_items(self: &Rc<Self>, items: Vec<Mapped>) {
        *self.items.borrow_mut() = items;
        self.version.set(self.version.get() + 1);
        self.schedule();
    }

    pub fn set_selected(self: &Rc<Self>, callsign: Option<String>) {
        if *self.selected.borrow() == callsign {
            return;
        }
        // Bring a station picked elsewhere into view.
        let target = callsign
            .as_ref()
            .and_then(|c| self.items.borrow().iter().find(|m| &m.station.callsign == c).map(|m| (m.link.latitude, m.link.longitude)));
        *self.selected.borrow_mut() = callsign;
        if let (Some((lat, lon)), Some(map)) = (target, self.simple.map()) {
            if !self.on_screen(lat, lon) {
                map.center_on(lat, lon);
            }
        }
        self.schedule();
    }

    /// The user's own position: a marker, and the first view (about 50 miles around it).
    pub fn set_home(self: &Rc<Self>, home: Option<(f64, f64)>) {
        self.home.set(home);
        self.version.set(self.version.get() + 1);
        self.home_layer.remove_all();
        if let Some((lat, lon)) = home {
            let pin = gtk::Image::builder().icon_name("go-home-symbolic").css_classes(["station-pin", "pin-home"]).tooltip_text("You").build();
            let marker = shumate::Marker::new();
            marker.set_location(lat, lon);
            marker.set_child(Some(&pin));
            self.home_layer.add_marker(&marker);
            if !self.centered.replace(true) {
                // A whole zoom level, so the tiles are drawn at their own size and stay sharp.
                self.viewport.set_zoom_level(9.0);
                if let Some(map) = self.simple.map() {
                    map.center_on(lat, lon);
                }
            }
        }
        self.schedule();
    }

    fn size(&self) -> (f64, f64) {
        (self.simple.width() as f64, self.simple.height() as f64)
    }

    fn project(&self, lat: f64, lon: f64) -> (f64, f64) {
        self.viewport.location_to_widget_coords(&self.simple, lat, lon)
    }

    fn on_screen(&self, lat: f64, lon: f64) -> bool {
        let (w, h) = self.size();
        let (x, y) = self.project(lat, lon);
        x >= 0.0 && y >= 0.0 && x <= w && y <= h
    }

    fn schedule(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.pending.set(false);
                p.redraw();
            }
        });
    }

    fn redraw(self: &Rc<Self>) {
        let (w, h) = self.size();
        if w < 1.0 || h < 1.0 {
            return;
        }
        let items = self.items.borrow();
        let selected = self.selected.borrow().clone();

        // Which stations are in view, and which are near enough to the edge to keep a pin.
        let mut in_view: Vec<usize> = Vec::new();
        let mut pinned: Vec<usize> = Vec::new();
        for (i, m) in items.iter().enumerate() {
            let (x, y) = self.project(m.link.latitude, m.link.longitude);
            if x >= -MARGIN && y >= -MARGIN && x <= w + MARGIN && y <= h + MARGIN {
                pinned.push(i);
                if x >= 0.0 && y >= 0.0 && x <= w && y <= h {
                    in_view.push(i);
                }
            }
        }

        // Pins, clustered on a grid fixed to the map. Markers follow the map on their own, so
        // they are only rebuilt when the stations, the grouping or the selection change.
        let zoom = self.viewport.zoom_level();
        let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for &i in &pinned {
            cells.entry(grid_cell(items[i].link.latitude, items[i].link.longitude, zoom)).or_default().push(i);
        }
        let mut groups: Vec<((i64, i64), Vec<usize>)> = cells.into_iter().collect();
        groups.sort();
        let drawing: Drawn = (self.version.get(), selected.clone(), groups);
        if self.drawn_pins.borrow().as_ref() != Some(&drawing) {
            self.pins.remove_all();
            for (_, members) in &drawing.2 {
                let marker = shumate::Marker::new();
                if let [only] = members[..] {
                    let m = &items[only];
                    marker.set_location(m.link.latitude, m.link.longitude);
                    marker.set_child(Some(&self.station_pin(m, selected.as_deref() == Some(m.station.callsign.as_str()))));
                } else {
                    let n = members.len() as f64;
                    let lat = members.iter().map(|&i| items[i].link.latitude).sum::<f64>() / n;
                    let lon = members.iter().map(|&i| items[i].link.longitude).sum::<f64>() / n;
                    marker.set_location(lat, lon);
                    let button = gtk::Button::builder()
                        .label(members.len().to_string())
                        .tooltip_text("Zoom in")
                        .css_classes(["station-pin", "pin-cluster"])
                        .build();
                    let weak = Rc::downgrade(self);
                    button.connect_clicked(move |_| {
                        if let Some(p) = weak.upgrade() {
                            if let Some(map) = p.simple.map() {
                                map.go_to_full(lat, lon, (p.viewport.zoom_level().round() + 2.0).min(17.0));
                            }
                        }
                    });
                    marker.set_child(Some(&button));
                }
                self.pins.add_marker(&marker);
            }
            *self.drawn_pins.borrow_mut() = Some(drawing);
        }

        // Summary of what is in view.
        let showing = (self.version.get(), in_view.clone());
        if self.drawn_summary.borrow().as_ref() == Some(&showing) {
            return;
        }
        *self.drawn_summary.borrow_mut() = Some(showing);
        let visible: Vec<&Mapped> = in_view.iter().map(|&i| &items[i]).collect();
        let count = |f: &dyn Fn(&&Mapped) -> bool| visible.iter().copied().filter(|m| f(m)).count().to_string();
        self.figures[0].set_label(&visible.len().to_string());
        self.figures[1].set_label(&count(&|m| m.station.kind() == Kind::Repeater));
        self.figures[2].set_label(&count(&|m| m.station.kind() == Kind::Link));
        self.figures[3].set_label(&count(&|m| m.station.status == Status::Busy));

        clear(&self.bands);
        clear(&self.nearest);
        if visible.is_empty() {
            return;
        }
        self.bands.append(&caption("By band"));
        let mut by_band: HashMap<&str, usize> = HashMap::new();
        for m in &visible {
            *by_band.entry(m.link.band()).or_default() += 1;
        }
        let most = by_band.values().copied().max().unwrap_or(1) as f64;
        for band in BAND_ORDER {
            let Some(&n) = by_band.get(band) else { continue };
            let row = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(6).build();
            row.append(&gtk::Label::builder().label(band).xalign(0.0).width_chars(8).css_classes(["caption"]).build());
            let bar = gtk::LevelBar::builder().min_value(0.0).max_value(most).value(n as f64).hexpand(true).valign(gtk::Align::Center).build();
            bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_LOW));
            bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_HIGH));
            bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_FULL));
            row.append(&bar);
            row.append(&gtk::Label::builder().label(n.to_string()).width_chars(3).xalign(1.0).css_classes(["caption", "dim-label", "numeric"]).build());
            self.bands.append(&row);
        }

        if let Some(home) = self.home.get() {
            let mut ranked: Vec<(f64, &Mapped)> = visible.iter().map(|m| (distance_m(home, (m.link.latitude, m.link.longitude)), *m)).collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            self.nearest.append(&caption("Nearest to you"));
            for (metres, m) in ranked.into_iter().take(4) {
                let row = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(6).build();
                row.append(&gtk::Label::builder().label(&m.station.callsign).xalign(0.0).hexpand(true).css_classes(["heading"]).build());
                let detail = match m.link.frequency_mhz {
                    Some(f) => format!("{f:.3} · {}", format_distance(metres)),
                    None => format_distance(metres),
                };
                row.append(&gtk::Label::builder().label(detail).css_classes(["caption", "dim-label", "numeric"]).build());
                let button = gtk::Button::builder().child(&row).css_classes(["flat", "nearest-row"]).build();
                let (weak, call) = (Rc::downgrade(self), m.station.callsign.clone());
                button.connect_clicked(move |_| {
                    if let Some(p) = weak.upgrade() {
                        p.pick(call.clone());
                    }
                });
                self.nearest.append(&button);
            }
        }
    }

    fn station_pin(self: &Rc<Self>, m: &Mapped, selected: bool) -> gtk::Box {
        let colour = if m.station.status == Status::Busy {
            "pin-busy"
        } else if m.station.kind() == Kind::Repeater {
            "pin-repeater"
        } else {
            "pin-link"
        };
        let mut tip = m.station.callsign.clone();
        if let Some(f) = m.link.frequency_mhz {
            tip.push_str(&format!("\n{f:.3} MHz"));
        }
        if let Some(t) = m.link.tone_hz {
            tip.push_str(&format!(" · tone {t:.1}"));
        }
        if !m.link.place.is_empty() {
            tip.push_str(&format!("\n{}", m.link.place));
        }
        let button = gtk::Button::builder()
            .icon_name("network-wireless-symbolic")
            .tooltip_text(tip)
            .halign(gtk::Align::Center)
            .css_classes(["station-pin", colour])
            .build();
        if selected {
            button.add_css_class("pin-selected");
        }
        let (weak, call) = (Rc::downgrade(self), m.station.callsign.clone());
        button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.pick(call.clone());
            }
        });
        let label = gtk::Label::builder().label(&m.station.callsign).css_classes(["pin-label"]).build();
        let pin = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        pin.append(&button);
        pin.append(&label);
        pin
    }

    fn pick(self: &Rc<Self>, callsign: String) {
        *self.selected.borrow_mut() = Some(callsign.clone());
        self.schedule();
        if let Some(f) = self.on_select.borrow().as_ref() {
            f(callsign);
        }
    }

    #[allow(dead_code)]
    pub fn summary_widget(&self) -> &gtk::Box {
        &self.summary
    }
}

fn caption(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["caption", "dim-label"]).build()
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}
