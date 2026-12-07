//! QSOLink for Linux: a GTK client for the EchoLink network.

mod audio;
mod map;
mod store;

use adw::prelude::*;
use echolink_core::directory::{DirectoryClient, Kind, Listing, Presence, Station, Status};
use echolink_core::linkstatus::LinkInfo;
use echolink_core::node::{EndReason, Event, Identity, Node, Peer, State as NodeState};
use gtk::{gdk, gio, glib};
use map::{MapPane, Mapped};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const APP_ID: &str = "org.northidaholabs.QSOLink";
const ECHO_TEST: &str = "*ECHOTEST*";
const MAX_TALK_SECONDS: u32 = 180;

const CSS: &str = r#"
.station-pin { min-width: 28px; min-height: 28px; padding: 0; border-radius: 14px; color: white;
               border: 2px solid white; box-shadow: 0 1px 3px alpha(black, 0.4); }
.pin-repeater, .pin-repeater:hover { background: #3584e4; }
.pin-link, .pin-link:hover { background: #2190a4; }
.pin-busy, .pin-busy:hover { background: #e66100; }
.pin-cluster, .pin-cluster:hover { background: #5e5c64; font-weight: bold; }
.pin-home { background: #9141ac; padding: 5px; }
.pin-selected { border-color: #f6d32d; border-width: 3px; }
.pin-label { font-size: 8.5pt; font-weight: 700; color: #241f31; text-shadow: 0 0 3px white, 0 0 3px white; }
.map-banner { padding: 6px 12px; border-radius: 99px; }
.busy-figure { color: #e66100; }
.nearest-row { padding: 2px 4px; min-height: 0; }
.talk { background: @accent_bg_color; color: @accent_fg_color; border-radius: 10px; min-height: 46px; font-weight: bold; }
.talk.active { background: @destructive_bg_color; }
.dot-online { color: #2ec27e; }
.dot-busy { color: #e66100; }
.receiving { color: #26a269; font-weight: bold; }
"#;

/// Results coming back to the main thread from worker threads.
enum Msg {
    SignedIn(Result<Listing, String>, String),
    Listing(Result<Listing, String>),
    Links(Result<Vec<LinkInfo>, String>),
    Home(String, Option<(f64, f64)>),
    Node(Event),
    Level(f32),
}

#[derive(Clone, PartialEq)]
enum Session {
    Idle,
    Connecting(String),
    Connected,
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Repeaters,
    Links,
    Conferences,
    Users,
}

const FILTERS: [(Filter, &str); 5] = [
    (Filter::All, "All"),
    (Filter::Repeaters, "Repeaters"),
    (Filter::Links, "Links"),
    (Filter::Conferences, "Conferences"),
    (Filter::Users, "Users"),
];

struct State {
    settings: store::Settings,
    password: String,
    signed_in: bool,
    stations: Vec<Station>,
    links: HashMap<String, LinkInfo>,
    filter: Filter,
    search: String,
    selected: Option<String>,
    session: Session,
    remote_callsign: String,
    remote_name: String,
    transmitting: bool,
    refreshing: bool,
    loading_links: bool,
    node: Option<Arc<Node>>,
    audio: audio::AudioIo,
    demo: Option<String>,
    talk_limit: Option<glib::SourceId>,
}

struct App {
    window: adw::ApplicationWindow,
    tx: async_channel::Sender<Msg>,
    state: RefCell<State>,
    syncing: Cell<bool>,
    map: Rc<MapPane>,

    title: adw::WindowTitle,
    banner: adw::Banner,
    pages: gtk::Stack,
    header_tools: gtk::Box,
    // Setup page
    callsign_row: adw::EntryRow,
    name_row: adw::EntryRow,
    location_row: adw::EntryRow,
    password_row: adw::PasswordEntryRow,
    sign_in: gtk::Button,
    setup_spinner: gtk::Spinner,
    setup_error: gtk::Label,
    // Main page
    list_store: gio::ListStore,
    selection: gtk::SingleSelection,
    views: gtk::Stack,
    map_toggle: gtk::ToggleButton,
    refresh: gtk::Button,
    // Session bar
    bar: gtk::Stack,
    connect: gtk::Button,
    calling: gtk::Label,
    remote_title: gtk::Label,
    remote_sub: gtk::Label,
    receiving: gtk::Label,
    talk: gtk::Box,
    talk_label: gtk::Label,
    level: gtk::LevelBar,
    info: gtk::Label,
    chat: gtk::Box,
}

fn now_hhmm() -> String {
    glib::DateTime::now_local().ok().and_then(|d| d.format("%H:%M").ok()).map(|s| s.to_string()).unwrap_or_else(|| "00:00".into())
}

fn main() -> glib::ExitCode {
    let _ = gst::init();
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        App::build(app).window.present();
    });
    app.run()
}

impl App {
    fn build(application: &adw::Application) -> Rc<App> {
        let (tx, rx) = async_channel::unbounded::<Msg>();
        let settings = store::Settings::load();

        // Header
        let title = adw::WindowTitle::new("QSOLink", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        let list_toggle = gtk::ToggleButton::builder().icon_name("view-list-symbolic").tooltip_text("Station list").active(true).build();
        let map_toggle = gtk::ToggleButton::builder().icon_name("mark-location-symbolic").tooltip_text("Map").build();
        map_toggle.set_group(Some(&list_toggle));
        let view_switch = gtk::Box::builder().css_classes(["linked"]).build();
        view_switch.append(&list_toggle);
        view_switch.append(&map_toggle);
        let refresh = gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text("Refresh the station list").build();
        let station_button = gtk::Button::builder().icon_name("avatar-default-symbolic").tooltip_text("Your station details").build();
        let header_tools = gtk::Box::builder().spacing(6).visible(false).build();
        header_tools.append(&view_switch);
        let header_end = gtk::Box::builder().spacing(6).build();
        header_end.append(&refresh);
        header_end.append(&station_button);
        header.pack_start(&header_tools);
        header.pack_end(&header_end);
        header_tools.bind_property("visible", &header_end, "visible").sync_create().build();

        let banner = adw::Banner::new("");
        banner.set_button_label(Some("Dismiss"));

        // Setup page
        let callsign_row = adw::EntryRow::builder().title("Callsign").text(&settings.callsign).build();
        let name_row = adw::EntryRow::builder().title("Name").text(&settings.name).build();
        let location_row = adw::EntryRow::builder().title("Location (City, State)").text(&settings.location).build();
        let password_row = adw::PasswordEntryRow::builder().title("EchoLink password").build();
        let group = adw::PreferencesGroup::new();
        for row in [callsign_row.upcast_ref::<gtk::Widget>(), name_row.upcast_ref(), location_row.upcast_ref(), password_row.upcast_ref()] {
            group.add(row);
        }
        let setup_error = gtk::Label::builder().wrap(true).xalign(0.0).visible(false).css_classes(["error"]).build();
        let sign_in = gtk::Button::builder().label("Sign In").css_classes(["suggested-action", "pill"]).build();
        let setup_spinner = gtk::Spinner::new();
        let footnote = gtk::Label::builder()
            .label("Your callsign has to be validated at echolink.org before the directory will let you in.")
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["caption", "dim-label"])
            .build();
        let setup_actions = gtk::Box::builder().spacing(12).build();
        setup_actions.append(&footnote);
        setup_actions.append(&setup_spinner);
        setup_actions.append(&sign_in);
        let setup = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(16).valign(gtk::Align::Center).margin_start(24).margin_end(24).build();
        setup.append(&gtk::Label::builder().label("Sign in to EchoLink").xalign(0.0).css_classes(["title-2"]).build());
        setup.append(&group);
        setup.append(&setup_error);
        setup.append(&setup_actions);
        let setup_page = adw::Clamp::builder().maximum_size(440).child(&setup).build();

        // Main page: filter, search, list or map, session bar
        let filters = gtk::Box::builder().css_classes(["linked"]).homogeneous(true).margin_start(12).margin_end(12).margin_top(8).build();
        let mut filter_buttons: Vec<(Filter, gtk::ToggleButton)> = Vec::new();
        for (filter, label) in FILTERS {
            let b = gtk::ToggleButton::builder().label(label).active(filter == Filter::All).build();
            if let Some((_, first)) = filter_buttons.first() {
                b.set_group(Some(first));
            }
            filters.append(&b);
            filter_buttons.push((filter, b));
        }
        let search = gtk::SearchEntry::builder().placeholder_text("Callsign, place, or node number").margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();

        let list_store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::SingleSelection::builder().model(&list_store).autoselect(false).can_unselect(true).build();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let row = gtk::Box::builder().spacing(10).margin_top(3).margin_bottom(3).margin_start(4).margin_end(4).build();
            row.append(&gtk::Label::new(Some("●")));
            let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).build();
            text.append(&gtk::Label::builder().xalign(0.0).css_classes(["heading"]).build());
            text.append(&gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["caption", "dim-label"]).build());
            row.append(&text);
            row.append(&gtk::Label::builder().css_classes(["caption", "dim-label", "numeric"]).build());
            item.set_child(Some(&row));
        });
        factory.connect_bind(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
            let (Some(object), Some(row)) = (item.item().and_downcast::<glib::BoxedAnyObject>(), item.child()) else { return };
            let station = object.borrow::<Station>();
            let (Some(dot), Some(text), Some(node)) = (row.first_child(), row.first_child().and_then(|d| d.next_sibling()), row.last_child()) else { return };
            let busy = station.status == Status::Busy;
            dot.set_css_classes(&[if busy { "dot-busy" } else { "dot-online" }]);
            dot.set_tooltip_text(Some(if busy { "Busy" } else { "Online" }));
            if let Some(call) = text.first_child().and_downcast::<gtk::Label>() {
                call.set_label(&station.callsign);
            }
            if let Some(desc) = text.last_child().and_downcast::<gtk::Label>() {
                desc.set_label(&station.description);
                desc.set_visible(!station.description.is_empty());
            }
            if let Some(node) = node.downcast_ref::<gtk::Label>() {
                node.set_label(&station.node_id.to_string());
            }
        });
        let list_view = gtk::ListView::new(Some(selection.clone()), Some(factory));
        let list_scroll = gtk::ScrolledWindow::builder().child(&list_view).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();

        let map = MapPane::new();
        let views = gtk::Stack::new();
        views.add_named(&list_scroll, Some("list"));
        views.add_named(&map.root, Some("map"));

        // Session bar: always the one next thing to do
        let idle = gtk::Box::builder().spacing(12).build();
        idle.append(&gtk::Label::builder().label("Pick a station to connect.").xalign(0.0).hexpand(true).css_classes(["dim-label"]).build());
        let echo_test = gtk::Button::builder().label("Test My Audio").tooltip_text("Connects to the EchoLink echo server, which plays back what you say").build();
        idle.append(&echo_test);

        let connect = gtk::Button::builder().css_classes(["suggested-action"]).build();

        let calling_row = gtk::Box::builder().spacing(10).build();
        let calling_spinner = gtk::Spinner::builder().spinning(true).build();
        let calling = gtk::Label::builder().xalign(0.0).hexpand(true).build();
        let cancel = gtk::Button::with_label("Cancel");
        calling_row.append(&calling_spinner);
        calling_row.append(&calling);
        calling_row.append(&cancel);

        let connected = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
        let who = gtk::Box::builder().spacing(8).build();
        let remote_title = gtk::Label::builder().css_classes(["title-3"]).build();
        let remote_sub = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label"]).build();
        let receiving = gtk::Label::builder().label("Receiving").visible(false).css_classes(["receiving"]).build();
        let disconnect = gtk::Button::with_label("Disconnect");
        who.append(&remote_title);
        who.append(&remote_sub);
        who.append(&receiving);
        who.append(&disconnect);
        let talk_label = gtk::Label::builder().label("Hold to Talk  (or tap Space)").hexpand(true).build();
        let talk = gtk::Box::builder().css_classes(["talk"]).build();
        talk.append(&talk_label);
        talk.set_accessible_role(gtk::AccessibleRole::Button);
        let level = gtk::LevelBar::builder().min_value(0.0).max_value(1.0).build();
        let info = gtk::Label::builder().xalign(0.0).wrap(true).selectable(true).css_classes(["monospace", "caption"]).build();
        let chat = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).build();
        let chat_entry = gtk::Entry::builder().placeholder_text("Message").build();
        let details_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_top(6).build();
        details_box.append(&info);
        details_box.append(&chat);
        details_box.append(&chat_entry);
        let details = gtk::Expander::builder().label("Details and chat").child(&details_box).build();
        connected.append(&who);
        connected.append(&talk);
        connected.append(&level);
        connected.append(&details);

        let bar = gtk::Stack::builder().vhomogeneous(false).margin_top(10).margin_bottom(10).margin_start(12).margin_end(12).build();
        bar.add_named(&idle, Some("idle"));
        bar.add_named(&connect, Some("pick"));
        bar.add_named(&calling_row, Some("calling"));
        bar.add_named(&connected, Some("connected"));

        let main_page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        main_page.append(&filters);
        main_page.append(&search);
        main_page.append(&views);
        main_page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        main_page.append(&bar);

        let pages = gtk::Stack::new();
        pages.add_named(&setup_page, Some("setup"));
        pages.add_named(&main_page, Some("main"));

        let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        content.append(&banner);
        content.append(&pages);
        pages.set_vexpand(true);
        let shell = adw::ToolbarView::new();
        shell.add_top_bar(&header);
        shell.set_content(Some(&content));
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("QSOLink")
            .default_width(480)
            .default_height(720)
            .content(&shell)
            .build();

        let demo = std::env::var("QSOLINK_DEMO").ok();
        let start_in_map = settings.map_view;
        let app = Rc::new(App {
            window,
            tx,
            state: RefCell::new(State {
                settings,
                password: String::new(),
                signed_in: false,
                stations: Vec::new(),
                links: HashMap::new(),
                filter: Filter::All,
                search: String::new(),
                selected: None,
                session: Session::Idle,
                remote_callsign: String::new(),
                remote_name: String::new(),
                transmitting: false,
                refreshing: false,
                loading_links: false,
                node: None,
                audio: audio::AudioIo::new(),
                demo,
                talk_limit: None,
            }),
            syncing: Cell::new(false),
            map,
            title,
            banner,
            pages,
            header_tools,
            callsign_row,
            name_row,
            location_row,
            password_row,
            sign_in,
            setup_spinner,
            setup_error,
            list_store,
            selection,
            views,
            map_toggle,
            refresh,
            bar,
            connect,
            calling,
            remote_title,
            remote_sub,
            receiving,
            talk,
            talk_label,
            level,
            info,
            chat,
        });

        // --- Wiring. Handlers hold weak references; the message loop below holds the strong one.
        macro_rules! on {
            ($app:ident => $body:expr) => {{
                let weak = Rc::downgrade(&app);
                move || {
                    if let Some($app) = weak.upgrade() {
                        $body
                    }
                }
            }};
        }

        let f = on!(a => a.sign_in_from_form());
        app.sign_in.connect_clicked(move |_| f());
        let f = on!(a => a.sign_in_from_form());
        app.password_row.connect_entry_activated(move |_| f());
        let f = on!(a => a.banner.set_revealed(false));
        app.banner.connect_button_clicked(move |_| f());
        let f = on!(a => a.refresh_directory());
        app.refresh.connect_clicked(move |_| f());
        let f = on!(a => a.show_station_dialog());
        station_button.connect_clicked(move |_| f());
        let f = on!(a => a.connect_echo_test());
        echo_test.connect_clicked(move |_| f());
        let f = on!(a => a.connect_selected());
        app.connect.connect_clicked(move |_| f());
        let f = on!(a => a.connect_selected());
        list_view.connect_activate(move |_, _| f());
        let f = on!(a => a.disconnect());
        cancel.connect_clicked(move |_| f());
        let f = on!(a => a.disconnect());
        disconnect.connect_clicked(move |_| f());

        let weak = Rc::downgrade(&app);
        app.map_toggle.connect_toggled(move |b| {
            if let Some(a) = weak.upgrade() {
                a.set_view(b.is_active());
            }
        });
        for (filter, button) in filter_buttons {
            let weak = Rc::downgrade(&app);
            button.connect_toggled(move |b| {
                if let (true, Some(a)) = (b.is_active(), weak.upgrade()) {
                    a.state.borrow_mut().filter = filter;
                    a.refresh_list();
                }
            });
        }
        let weak = Rc::downgrade(&app);
        search.connect_search_changed(move |entry| {
            if let Some(a) = weak.upgrade() {
                a.state.borrow_mut().search = entry.text().trim().to_lowercase();
                a.refresh_list();
            }
        });
        let weak = Rc::downgrade(&app);
        app.selection.connect_selected_item_notify(move |selection| {
            let Some(a) = weak.upgrade() else { return };
            if a.syncing.get() {
                return;
            }
            let picked = selection.selected_item().and_downcast::<glib::BoxedAnyObject>().map(|o| o.borrow::<Station>().callsign.clone());
            a.select(picked, true);
        });
        let weak = Rc::downgrade(&app);
        app.map.connect_select(move |callsign| {
            if let Some(a) = weak.upgrade() {
                a.select(Some(callsign), false);
            }
        });

        // Talk: press and hold, or tap Space to start and stop.
        let press = gtk::GestureClick::new();
        let f = on!(a => a.start_talking());
        press.connect_pressed(move |_, _, _, _| f());
        let f = on!(a => a.stop_talking());
        press.connect_released(move |_, _, _, _| f());
        let f = on!(a => a.stop_talking());
        press.connect_cancel(move |_, _| f());
        app.talk.add_controller(press);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&app);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(a) = weak.upgrade() else { return glib::Propagation::Proceed };
            let typing = gtk::prelude::GtkWindowExt::focus(&a.window).is_some_and(|w| w.is::<gtk::Text>() || w.is::<gtk::Entry>());
            if key == gdk::Key::space && !typing && a.state.borrow().session == Session::Connected {
                a.toggle_talking();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        app.window.add_controller(keys);

        let weak = Rc::downgrade(&app);
        chat_entry.connect_activate(move |entry| {
            if let Some(a) = weak.upgrade() {
                a.send_chat(&entry.text());
                entry.set_text("");
            }
        });

        let weak = Rc::downgrade(&app);
        app.window.connect_close_request(move |_| {
            if let Some(a) = weak.upgrade() {
                a.sign_off();
            }
            glib::Propagation::Proceed
        });

        // Refresh the directory every five minutes while signed in.
        let weak = Rc::downgrade(&app);
        glib::timeout_add_seconds_local(300, move || match weak.upgrade() {
            Some(a) => {
                a.refresh_directory();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });

        // Results from worker threads.
        let strong = app.clone();
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                strong.handle(msg);
            }
        });

        // First state: demo data, a saved sign-in, or the setup form.
        let demo = app.state.borrow().demo.clone();
        if let Some(mode) = demo {
            app.load_demo(mode == "connected");
        } else {
            let callsign = app.state.borrow().settings.callsign.clone();
            if !callsign.is_empty() {
                if let Some(saved) = store::load_password(&callsign) {
                    app.sign_in_with(saved);
                }
            }
        }
        if start_in_map {
            app.map_toggle.set_active(true);
        }
        app
    }

    // MARK: messages from worker threads

    fn handle(self: &Rc<Self>, msg: Msg) {
        match msg {
            Msg::SignedIn(result, password) => {
                self.setup_spinner.set_spinning(false);
                self.sign_in.set_sensitive(true);
                match result {
                    Ok(listing) => {
                        let callsign = {
                            let mut st = self.state.borrow_mut();
                            st.password = password.clone();
                            st.signed_in = true;
                            st.settings.save();
                            st.settings.callsign.clone()
                        };
                        store::save_password(&callsign, &password);
                        self.setup_error.set_visible(false);
                        if let Err(why) = self.start_node() {
                            self.notice(Some(&why));
                        }
                        self.show_main();
                        self.apply_listing(listing);
                    }
                    Err(why) => {
                        self.setup_error.set_label(&why);
                        self.setup_error.set_visible(true);
                    }
                }
            }
            Msg::Listing(result) => {
                self.state.borrow_mut().refreshing = false;
                self.refresh.set_sensitive(true);
                match result {
                    Ok(listing) => self.apply_listing(listing),
                    Err(why) => self.notice(Some(&why)),
                }
            }
            Msg::Links(result) => {
                self.state.borrow_mut().loading_links = false;
                match result {
                    Ok(links) if !links.is_empty() => {
                        self.state.borrow_mut().links = links.into_iter().map(|l| (l.callsign.clone(), l)).collect();
                    }
                    Ok(_) => {}
                    Err(_) => {
                        if self.state.borrow().links.is_empty() {
                            self.notice(Some("Could not load station locations from echolink.org."));
                        }
                    }
                }
                self.refresh_list();
            }
            Msg::Home(text, place) => {
                if let Some(place) = place {
                    let mut st = self.state.borrow_mut();
                    st.settings.home_text = text;
                    st.settings.home = Some(place);
                    st.settings.save();
                    drop(st);
                    self.map.set_home(Some(place));
                }
            }
            Msg::Node(event) => self.node_event(event),
            Msg::Level(peak) => self.level.set_value((peak as f64 * 1.5).min(1.0)),
        }
    }

    fn notice(&self, text: Option<&str>) {
        if let Some(text) = text {
            self.banner.set_title(text);
        }
        self.banner.set_revealed(text.is_some());
    }

    fn show_main(&self) {
        self.pages.set_visible_child_name("main");
        self.header_tools.set_visible(true);
    }

    // MARK: directory

    fn sign_in_from_form(self: &Rc<Self>) {
        let password = self.password_row.text().to_string();
        {
            let mut st = self.state.borrow_mut();
            st.settings.callsign = self.callsign_row.text().trim().to_uppercase();
            st.settings.name = self.name_row.text().trim().to_string();
            st.settings.location = self.location_row.text().trim().to_string();
            if st.settings.callsign.is_empty() || password.is_empty() {
                drop(st);
                self.setup_error.set_label("Enter your callsign and EchoLink password.");
                self.setup_error.set_visible(true);
                return;
            }
        }
        self.sign_in_with(password);
    }

    fn sign_in_with(self: &Rc<Self>, password: String) {
        self.setup_error.set_visible(false);
        self.setup_spinner.set_spinning(true);
        self.sign_in.set_sensitive(false);
        let (callsign, location) = {
            let st = self.state.borrow();
            (st.settings.callsign.clone(), st.settings.location.clone())
        };
        let (tx, time) = (self.tx.clone(), now_hhmm());
        thread::spawn(move || {
            let directory = DirectoryClient::default();
            let result = directory
                .register(&callsign, &password, Presence::Online, &location, &time)
                .and_then(|_| directory.stations())
                .map_err(|e| e.to_string());
            let _ = tx.send_blocking(Msg::SignedIn(result, password));
        });
    }

    fn refresh_directory(self: &Rc<Self>) {
        let (callsign, password, location, presence) = {
            let mut st = self.state.borrow_mut();
            if !st.signed_in || st.refreshing || st.demo.is_some() {
                return;
            }
            st.refreshing = true;
            let presence = if st.session == Session::Idle { Presence::Online } else { Presence::Busy };
            (st.settings.callsign.clone(), st.password.clone(), st.settings.location.clone(), presence)
        };
        self.refresh.set_sensitive(false);
        let (tx, time) = (self.tx.clone(), now_hhmm());
        thread::spawn(move || {
            let directory = DirectoryClient::default();
            let result = directory
                .register(&callsign, &password, presence, &location, &time)
                .and_then(|_| directory.stations())
                .map_err(|e| e.to_string());
            let _ = tx.send_blocking(Msg::Listing(result));
        });
    }

    fn apply_listing(self: &Rc<Self>, mut listing: Listing) {
        listing.stations.sort_by_key(|s| s.callsign.to_lowercase());
        self.state.borrow_mut().stations = listing.stations;
        self.refresh_list();
    }

    /// Tell the directory we are gone. Called while closing; never holds up quitting for long.
    fn sign_off(&self) {
        let (callsign, password, location, signed_in) = {
            let mut st = self.state.borrow_mut();
            st.audio.stop_capture();
            st.audio.stop_playback();
            st.node = None;
            (st.settings.callsign.clone(), st.password.clone(), st.settings.location.clone(), st.signed_in && st.demo.is_none())
        };
        if !signed_in {
            return;
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let time = now_hhmm();
        thread::spawn(move || {
            let _ = DirectoryClient::default().register(&callsign, &password, Presence::Offline, &location, &time);
            let _ = done_tx.send(());
        });
        let _ = done_rx.recv_timeout(Duration::from_secs(3));
    }

    // MARK: the list, the map, and what is selected

    fn visible_stations(st: &State) -> Vec<Station> {
        st.stations
            .iter()
            .filter(|s| match st.filter {
                Filter::All => true,
                Filter::Repeaters => s.kind() == Kind::Repeater,
                Filter::Links => s.kind() == Kind::Link,
                Filter::Conferences => s.kind() == Kind::Conference,
                Filter::Users => s.kind() == Kind::User,
            })
            .filter(|s| {
                st.search.is_empty()
                    || s.callsign.to_lowercase().contains(&st.search)
                    || s.description.to_lowercase().contains(&st.search)
                    || s.node_id.to_string() == st.search
            })
            .cloned()
            .collect()
    }

    fn refresh_list(self: &Rc<Self>) {
        let (visible, mapped, selected, subtitle, banner) = {
            let st = self.state.borrow();
            let visible = Self::visible_stations(&st);
            let mapped: Vec<Mapped> = visible
                .iter()
                .filter_map(|s| st.links.get(&s.callsign).map(|l| Mapped { station: s.clone(), link: l.clone() }))
                .collect();
            let banner = if st.loading_links && st.links.is_empty() {
                Some("Loading station locations…")
            } else if matches!(st.filter, Filter::Conferences | Filter::Users) {
                Some("Only links and repeaters publish a location.")
            } else if mapped.is_empty() && !st.links.is_empty() {
                Some("No located stations match.")
            } else {
                None
            };
            (visible, mapped, st.selected.clone(), format!("{} · {} stations", st.settings.callsign, st.stations.len()), banner)
        };
        self.syncing.set(true);
        self.list_store.remove_all();
        let rows: Vec<glib::BoxedAnyObject> = visible.iter().cloned().map(glib::BoxedAnyObject::new).collect();
        self.list_store.extend_from_slice(&rows);
        let position = selected.as_ref().and_then(|c| visible.iter().position(|s| &s.callsign == c));
        self.selection.set_selected(position.map(|p| p as u32).unwrap_or(gtk::INVALID_LIST_POSITION));
        self.syncing.set(false);
        self.title.set_subtitle(&subtitle);
        self.map.set_banner(banner);
        self.map.set_items(mapped);
        self.update_bar();
    }

    fn select(self: &Rc<Self>, callsign: Option<String>, from_list: bool) {
        self.state.borrow_mut().selected = callsign.clone();
        if from_list {
            self.map.set_selected(callsign);
        } else {
            let position = {
                let st = self.state.borrow();
                callsign.as_ref().and_then(|c| Self::visible_stations(&st).iter().position(|s| &s.callsign == c))
            };
            self.syncing.set(true);
            self.selection.set_selected(position.map(|p| p as u32).unwrap_or(gtk::INVALID_LIST_POSITION));
            self.syncing.set(false);
        }
        self.update_bar();
    }

    fn set_view(self: &Rc<Self>, map: bool) {
        self.views.set_visible_child_name(if map { "map" } else { "list" });
        let load = {
            let mut st = self.state.borrow_mut();
            st.settings.map_view = map;
            if st.demo.is_none() {
                st.settings.save();
            }
            map && st.demo.is_none()
        };
        if load {
            self.load_links();
            self.locate_home();
        }
    }

    /// Load link positions from the cache, and fetch fresh ones if the cache is over 12 hours old.
    fn load_links(self: &Rc<Self>) {
        let fetch = {
            let mut st = self.state.borrow_mut();
            if st.loading_links {
                return;
            }
            let (cached, age) = store::load_links_cache();
            if st.links.is_empty() && !cached.is_empty() {
                st.links = cached.into_iter().map(|l| (l.callsign.clone(), l)).collect();
            }
            let stale = st.links.is_empty() || age > Duration::from_secs(12 * 3600);
            st.loading_links = stale;
            stale
        };
        self.refresh_list();
        if fetch {
            let tx = self.tx.clone();
            thread::spawn(move || {
                let _ = tx.send_blocking(Msg::Links(store::fetch_links()));
            });
        }
    }

    /// Turn the Location text into coordinates, once per distinct text.
    fn locate_home(self: &Rc<Self>) {
        let (text, known) = {
            let st = self.state.borrow();
            let text = st.settings.location.trim().to_string();
            let known = if text == st.settings.home_text { st.settings.home } else { None };
            (text, known)
        };
        if text.is_empty() {
            self.map.set_home(None);
        } else if known.is_some() {
            self.map.set_home(known);
        } else {
            let tx = self.tx.clone();
            thread::spawn(move || {
                let place = store::geocode(&text);
                let _ = tx.send_blocking(Msg::Home(text, place));
            });
        }
    }

    // MARK: contacts

    fn identity(st: &State) -> Identity {
        let s = &st.settings;
        let lines: Vec<String> = [format!("Station {}", s.callsign), s.name.clone(), s.location.clone(), "QSOLink for Linux".to_string()]
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect();
        Identity { callsign: s.callsign.clone(), name: s.name.clone(), info: lines.join("\n") + "\n" }
    }

    fn start_node(self: &Rc<Self>) -> Result<(), String> {
        let mut st = self.state.borrow_mut();
        let identity = Self::identity(&st);
        if let Some(node) = &st.node {
            node.set_identity(identity);
            node.set_accept_incoming(st.settings.accept_incoming);
            return Ok(());
        }
        let tx = self.tx.clone();
        let node = Node::start(identity, 5198, 5198, move |event| {
            let _ = tx.send_blocking(Msg::Node(event));
        })
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                "UDP ports 5198 and 5199 are in use. Quit any other EchoLink program and try again.".to_string()
            } else {
                format!("Could not open UDP ports 5198 and 5199: {e}")
            }
        })?;
        node.set_accept_incoming(st.settings.accept_incoming);
        st.node = Some(Arc::new(node));
        Ok(())
    }

    fn connect_to(self: &Rc<Self>, station: &Station) {
        {
            let mut st = self.state.borrow_mut();
            let Some(node) = st.node.clone() else { return };
            if st.session != Session::Idle {
                return;
            }
            st.remote_callsign = station.callsign.clone();
            st.remote_name.clear();
            st.session = Session::Connecting(station.callsign.clone());
            node.connect(Peer::new(&station.ip));
        }
        self.notice(None);
        self.info.set_label("");
        self.clear_chat();
        self.update_bar();
    }

    fn connect_selected(self: &Rc<Self>) {
        let station = {
            let st = self.state.borrow();
            st.selected.as_ref().and_then(|c| st.stations.iter().find(|s| &s.callsign == c).cloned())
        };
        if let Some(station) = station {
            self.connect_to(&station);
        }
    }

    fn connect_echo_test(self: &Rc<Self>) {
        let station = self.state.borrow().stations.iter().find(|s| s.callsign == ECHO_TEST).cloned();
        match station {
            Some(station) => self.connect_to(&station),
            None => self.notice(Some("The echo test server is not in the station list right now.")),
        }
    }

    fn disconnect(self: &Rc<Self>) {
        self.stop_talking();
        if let Some(node) = &self.state.borrow().node {
            node.disconnect();
        }
    }

    fn node_event(self: &Rc<Self>, event: Event) {
        match event {
            Event::State(NodeState::Connecting(_), _) => {}
            Event::State(NodeState::Connected(_), _) => {
                let incoming = {
                    let mut st = self.state.borrow_mut();
                    let incoming = st.session == Session::Idle;
                    st.session = Session::Connected;
                    incoming
                };
                if incoming {
                    self.info.set_label("");
                    self.clear_chat();
                }
                self.update_bar();
                self.refresh_directory();
            }
            Event::State(NodeState::Idle, reason) => {
                self.stop_talking();
                let (who, was_connecting) = {
                    let mut st = self.state.borrow_mut();
                    st.audio.stop_playback();
                    let was_connecting = matches!(st.session, Session::Connecting(_));
                    st.session = Session::Idle;
                    let who = if st.remote_callsign.is_empty() { "The station".to_string() } else { st.remote_callsign.clone() };
                    (who, was_connecting)
                };
                self.level.set_value(0.0);
                self.receiving.set_visible(false);
                match reason {
                    Some(EndReason::NoAnswer) => self.notice(Some(&format!(
                        "No answer from {who}. If this happens with every station, your router is probably blocking UDP ports 5198 and 5199."
                    ))),
                    Some(EndReason::Remote) if was_connecting => self.notice(Some(&format!("{who} is not taking calls right now."))),
                    Some(EndReason::Remote) => self.notice(Some(&format!("{who} disconnected."))),
                    Some(EndReason::TimedOut) => self.notice(Some(&format!("Lost contact with {who}."))),
                    Some(EndReason::Local) | None => {}
                }
                self.update_bar();
                self.refresh_directory();
            }
            Event::RemoteStation { callsign, name } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.remote_callsign = callsign;
                    st.remote_name = name;
                }
                self.update_bar();
            }
            Event::Info(text) => self.info.set_label(text.trim()),
            Event::Chat(text) => self.add_chat(&text),
            Event::Receiving(on) => {
                self.receiving.set_visible(on);
                if !on {
                    self.level.set_value(0.0);
                }
            }
            Event::Audio(samples) => {
                let mut st = self.state.borrow_mut();
                if !st.transmitting {
                    let peak = st.audio.play(&samples);
                    drop(st);
                    self.level.set_value((peak as f64 * 1.5).min(1.0));
                }
            }
        }
    }

    fn update_bar(&self) {
        let st = self.state.borrow();
        match &st.session {
            Session::Idle => {
                let picked = st.selected.as_ref().filter(|c| st.stations.iter().any(|s| &&s.callsign == c));
                match picked {
                    Some(callsign) => {
                        self.connect.set_label(&format!("Connect to {callsign}"));
                        self.bar.set_visible_child_name("pick");
                    }
                    None => self.bar.set_visible_child_name("idle"),
                }
            }
            Session::Connecting(who) => {
                self.calling.set_label(&format!("Calling {who}…"));
                self.bar.set_visible_child_name("calling");
            }
            Session::Connected => {
                self.remote_title.set_label(&st.remote_callsign);
                self.remote_sub.set_label(&st.remote_name);
                self.bar.set_visible_child_name("connected");
            }
        }
    }

    fn clear_chat(&self) {
        while let Some(child) = self.chat.first_child() {
            self.chat.remove(&child);
        }
    }

    fn add_chat(&self, line: &str) {
        self.chat.append(&gtk::Label::builder().label(line).xalign(0.0).wrap(true).css_classes(["caption"]).build());
        let mut count = 0;
        let mut child = self.chat.first_child();
        while let Some(c) = child {
            count += 1;
            child = c.next_sibling();
        }
        if count > 6 {
            if let Some(first) = self.chat.first_child() {
                self.chat.remove(&first);
            }
        }
    }

    fn send_chat(&self, text: &str) {
        let message = text.trim();
        let st = self.state.borrow();
        if st.session != Session::Connected || message.is_empty() {
            return;
        }
        if let Some(node) = &st.node {
            node.send_chat(message);
        }
        let line = format!("{}>{}", st.settings.callsign, message);
        drop(st);
        self.add_chat(&line);
    }

    // MARK: talking

    fn start_talking(self: &Rc<Self>) {
        let result = {
            let mut st = self.state.borrow_mut();
            if st.session != Session::Connected || st.transmitting {
                return;
            }
            let Some(node) = st.node.clone() else { return };
            st.audio.stop_playback();
            let tx = self.tx.clone();
            let result = st.audio.start_capture(
                move |block| node.send_audio(block),
                move |peak| {
                    let _ = tx.try_send(Msg::Level(peak));
                },
            );
            if result.is_ok() {
                st.transmitting = true;
                let weak = Rc::downgrade(self);
                st.talk_limit = Some(glib::timeout_add_seconds_local_once(MAX_TALK_SECONDS, move || {
                    if let Some(a) = weak.upgrade() {
                        a.state.borrow_mut().talk_limit = None;
                        a.stop_talking();
                    }
                }));
            }
            result
        };
        match result {
            Ok(()) => {
                self.talk.add_css_class("active");
                self.talk_label.set_label("Transmitting");
            }
            Err(_) => self.notice(Some("Could not start the microphone.")),
        }
    }

    fn stop_talking(&self) {
        {
            let mut st = self.state.borrow_mut();
            if !st.transmitting {
                return;
            }
            if let Some(id) = st.talk_limit.take() {
                id.remove();
            }
            st.audio.stop_capture();
            st.transmitting = false;
        }
        self.talk.remove_css_class("active");
        self.talk_label.set_label("Hold to Talk  (or tap Space)");
        self.level.set_value(0.0);
    }

    fn toggle_talking(self: &Rc<Self>) {
        if self.state.borrow().transmitting {
            self.stop_talking();
        } else {
            self.start_talking();
        }
    }

    // MARK: station details

    fn show_station_dialog(self: &Rc<Self>) {
        let (name, location, accept) = {
            let st = self.state.borrow();
            (st.settings.name.clone(), st.settings.location.clone(), st.settings.accept_incoming)
        };
        let name_row = adw::EntryRow::builder().title("Name").text(name).build();
        let location_row = adw::EntryRow::builder().title("Location (City, State)").text(location).build();
        let accept_row = adw::SwitchRow::builder().title("Answer incoming calls").active(accept).build();
        let group = adw::PreferencesGroup::new();
        group.add(&name_row);
        group.add(&location_row);
        group.add(&accept_row);
        let done = gtk::Button::builder().label("Done").halign(gtk::Align::End).css_classes(["suggested-action"]).build();
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(16).margin_top(12).margin_bottom(18).margin_start(18).margin_end(18).build();
        body.append(&group);
        body.append(&done);
        let shell = adw::ToolbarView::new();
        shell.add_top_bar(&adw::HeaderBar::new());
        shell.set_content(Some(&body));
        let dialog = adw::Window::builder().title("Station").modal(true).transient_for(&self.window).default_width(400).content(&shell).build();
        let (weak, window) = (Rc::downgrade(self), dialog.clone());
        done.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                let in_map = {
                    let mut st = a.state.borrow_mut();
                    st.settings.name = name_row.text().trim().to_string();
                    st.settings.location = location_row.text().trim().to_string();
                    st.settings.accept_incoming = accept_row.is_active();
                    if st.demo.is_none() {
                        st.settings.save();
                    }
                    if let Some(node) = &st.node {
                        node.set_identity(Self::identity(&st));
                        node.set_accept_incoming(st.settings.accept_incoming);
                    }
                    st.settings.map_view && st.demo.is_none()
                };
                if in_map {
                    a.locate_home();
                }
                a.refresh_directory();
            }
            window.close();
        });
        dialog.present();
    }

    // MARK: demo

    /// Sample data for looking at the window without signing in (QSOLINK_DEMO=1 or =connected).
    fn load_demo(self: &Rc<Self>, connected: bool) {
        // (callsign, place, busy, node, latitude, longitude, MHz, tone); made-up stations.
        let located: [(&str, &str, bool, u32, f64, f64, f64, Option<f64>); 9] = [
            ("K7DEMO-R", "Moscow, ID", false, 482113, 46.801, -116.868, 146.82, Some(103.5)),
            ("W7DEMO-R", "Lewiston, ID", false, 390442, 46.458, -117.099, 444.9, Some(100.0)),
            ("N7DEMO-L", "Pullman, WA", true, 771204, 46.731, -117.179, 147.555, None),
            ("KD7DEMO-R", "Colfax, WA", false, 615220, 46.880, -117.364, 146.74, Some(110.9)),
            ("AA7DEMO-L", "Potlatch, ID", false, 248817, 46.922, -116.897, 446.05, Some(88.5)),
            ("KE7DEMO-R", "Deary, ID", false, 730164, 46.800, -116.556, 53.35, Some(100.0)),
            ("WA7DEMO-R", "Orofino, ID", true, 559031, 46.479, -116.255, 147.02, Some(103.5)),
            ("NB7DEMO-L", "St. Maries, ID", false, 804412, 47.314, -116.562, 223.94, None),
            ("W1DEMO-R", "Hartford, CT", false, 123456, 41.764, -72.685, 145.45, Some(127.3)),
        ];
        let others = [("*ECHOTEST*", "Conference Server", false, 9999), ("*DEMO*", "Sample conference", true, 531091), ("VK3DEMO", "Melbourne, Australia", false, 664531)];
        let station = |call: &str, description: String, busy: bool, node: u32| Station {
            callsign: call.to_string(),
            description,
            status: if busy { Status::Busy } else { Status::Online },
            time: "07:00".into(),
            node_id: node,
            ip: "192.0.2.1".into(),
        };
        {
            let mut st = self.state.borrow_mut();
            st.settings.callsign = "N0CALL".into();
            st.signed_in = true;
            st.stations = others.iter().map(|o| station(o.0, o.1.to_string(), o.2, o.3)).collect();
            st.stations.extend(located.iter().map(|l| station(l.0, format!("{} {:.3}", l.1, l.6), l.2, l.3)));
            st.links = located
                .iter()
                .map(|l| {
                    let link = LinkInfo {
                        callsign: l.0.to_string(),
                        node_id: l.3,
                        latitude: l.4,
                        longitude: l.5,
                        grid: String::new(),
                        place: l.1.to_string(),
                        frequency_mhz: Some(l.6),
                        tone_hz: l.7,
                        power_w: Some(50),
                        haat_m: Some(300),
                        antenna: "6dB omni".into(),
                    };
                    (l.0.to_string(), link)
                })
                .collect();
            if connected {
                st.session = Session::Connected;
                st.remote_callsign = "K7DEMO-R".into();
                st.remote_name = "Moscow Repeater".into();
            } else {
                st.selected = Some("K7DEMO-R".into());
            }
        }
        if connected {
            self.info.set_label("Station K7DEMO-R\nMoscow, ID 146.820 -600 PL 103.5");
            self.add_chat("K7DEMO-R>Welcome to the repeater");
            self.receiving.set_visible(true);
        }
        self.show_main();
        self.map.set_home(Some((46.7324, -117.0002)));
        self.refresh_list();
        self.map.set_selected(self.state.borrow().selected.clone());
    }
}
