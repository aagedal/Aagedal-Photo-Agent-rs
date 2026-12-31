//! SwiftUI's `CleanFeedController` and `CleanFeedPresenter`: the Clean Feed output goes to an
//! external display picked in the View menu ("Clean Feed Output": Off plus each display), as a
//! borderless window that covers that display, never takes focus or mouse clicks, and follows
//! display hot-plug. While Compare is open the feed shows both photos in its own layout
//! ("Clean Feed Comparison Layout"). ⇧⌘F turns it on or off.
//!
//! The chosen display and layout persist under SwiftUI's `cleanFeedDisplayID` and
//! `cleanFeedComparisonLayout` defaults. With no external display the View-menu items are
//! disabled, as in SwiftUI, and Develop's Clean Feed button opens the feed as an ordinary window
//! on the main display instead.

use super::clean_feed::CleanFeedWindow;
use super::*;
use gpui::{
    Action, AnyElement, App, DisplayId, Global, MenuItem, WindowBackgroundAppearance, WindowKind,
};
use std::time::Duration;

/// SwiftUI `UserDefaultsKeys.cleanFeedDisplayID` (an Int; absent means "first external").
pub(crate) const DISPLAY_KEY: &str = "cleanFeedDisplayID";
/// SwiftUI `UserDefaultsKeys.cleanFeedComparisonLayout` (`ComparisonLayout.rawValue`).
pub(crate) const LAYOUT_KEY: &str = "cleanFeedComparisonLayout";

/// How often display hot-plug and the Compare state are checked.
const MONITOR_INTERVAL: Duration = Duration::from_secs(1);

/// SwiftUI `ComparisonLayout`, for the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FeedLayout {
    #[default]
    SideBySide,
    Stacked,
    Wipe,
}

impl FeedLayout {
    pub(crate) const ALL: [FeedLayout; 3] = [FeedLayout::SideBySide, FeedLayout::Stacked, FeedLayout::Wipe];

    pub(crate) fn raw(self) -> &'static str {
        match self {
            FeedLayout::SideBySide => "sideBySide",
            FeedLayout::Stacked => "stacked",
            FeedLayout::Wipe => "wipe",
        }
    }

    pub(crate) fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.raw() == raw)
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            FeedLayout::SideBySide => tr!("Side by Side"),
            FeedLayout::Stacked => tr!("Stacked"),
            FeedLayout::Wipe => tr!("Wipe"),
        }
    }
}

/// A display the feed can go to (SwiftUI `CleanFeedController.DisplayOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeedDisplay {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// Pixel size, so a resolution change re-fits an open feed.
    pub(crate) size: (u32, u32),
}

/// What the View menu shows; `menus::refresh` reads it.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct CleanFeedMenu {
    pub(crate) displays: Vec<FeedDisplay>,
    /// The display the feed is on (SwiftUI `activeDisplaySelection`); `None` when off.
    pub(crate) active_display: Option<u64>,
    pub(crate) enabled: bool,
    pub(crate) layout: FeedLayout,
    pub(crate) presenting_comparison: bool,
}

impl Global for CleanFeedMenu {}

impl CleanFeedMenu {
    pub(crate) fn has_external_display(&self) -> bool {
        !self.displays.is_empty()
    }

    pub(crate) fn toggle_title(&self) -> &'static str {
        if self.enabled { tr!("Turn Off Clean Feed") } else { tr!("Turn On Clean Feed") }
    }
}

/// View › Clean Feed Output › Off / a display.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = apa_menu, no_json)]
pub(crate) struct SelectCleanFeedOutput {
    pub(crate) display: Option<u64>,
}

/// View › Clean Feed Comparison Layout › a layout.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = apa_menu, no_json)]
pub(crate) struct SetCleanFeedLayout {
    pub(crate) layout: FeedLayout,
}

/// The View menu's Clean Feed block, in SwiftUI's order: the output picker, the comparison
/// layout picker, a divider and `toggle` (Turn On / Off Clean Feed).
pub(crate) fn menu_items(feed: &CleanFeedMenu, toggle: MenuItem) -> Vec<MenuItem> {
    let no_display = !feed.has_external_display();
    let mut items = vec![
        MenuItem::action(tr!("Clean Feed Output"), SelectCleanFeedOutput { display: None }).disabled(true),
        MenuItem::action(tr!("Off"), SelectCleanFeedOutput { display: None })
            .checked(feed.active_display.is_none())
            .disabled(no_display),
    ];
    items.extend(feed.displays.iter().map(|d| {
        MenuItem::action(d.name.clone(), SelectCleanFeedOutput { display: Some(d.id) })
            .checked(feed.active_display == Some(d.id))
            .disabled(no_display)
    }));
    let layout_disabled = !feed.enabled || !feed.presenting_comparison;
    items.push(MenuItem::separator());
    items.push(
        MenuItem::action(tr!("Clean Feed Comparison Layout"), SetCleanFeedLayout { layout: feed.layout })
            .disabled(true),
    );
    items.extend(FeedLayout::ALL.into_iter().map(|layout| {
        MenuItem::action(layout.title(), SetCleanFeedLayout { layout })
            .checked(feed.layout == layout)
            .disabled(layout_disabled)
    }));
    items.push(MenuItem::separator());
    items.push(toggle.disabled(no_display));
    items
}

/// Registers the menu actions.
pub(crate) fn install(cx: &mut App) {
    cx.on_action(|a: &SelectCleanFeedOutput, cx| {
        let display = a.display;
        with_main_app(cx, move |app, cx| app.select_clean_feed_output(display, cx));
    });
    cx.on_action(|a: &SetCleanFeedLayout, cx| {
        let layout = a.layout;
        with_main_app(cx, move |app, cx| app.set_clean_feed_layout(layout, cx));
    });
}

fn with_main_app(cx: &mut App, f: impl FnOnce(&mut PhotoApp, &mut Context<PhotoApp>)) {
    if let Some(handle) = cx.windows().into_iter().find_map(|w| w.downcast::<PhotoApp>()) {
        let _ = handle.update(cx, |app, _, cx| f(app, cx));
    }
}

/// SwiftUI `feedDisplayOptions` naming: the screen's name ("Display N" when it has none), with
/// size and a counter added when several screens share a name.
pub(crate) fn name_displays(screens: &[(u64, Option<String>, (u32, u32))]) -> Vec<FeedDisplay> {
    let base = |index: usize, name: &Option<String>| match name {
        Some(n) if !n.is_empty() => n.clone(),
        _ => tr!("Display %lld", index + 1),
    };
    let bases: Vec<String> = screens.iter().enumerate().map(|(i, (_, n, _))| base(i, n)).collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    screens
        .iter()
        .zip(&bases)
        .map(|((id, _, (w, h)), base)| {
            let shared = bases.iter().filter(|b| *b == base).count() > 1;
            let name = if shared {
                let n = seen.entry(base.clone()).or_insert(0);
                *n += 1;
                format!("{base} ({w}×{h} #{n})")
            } else {
                base.clone()
            };
            FeedDisplay { id: *id, name, size: (*w, *h) }
        })
        .collect()
}

/// Where the feed should go: the saved display if still connected, else the first one.
pub(crate) fn resolve_target(saved: Option<u64>, displays: &[FeedDisplay]) -> Option<u64> {
    saved
        .filter(|id| displays.iter().any(|d| d.id == *id))
        .or_else(|| displays.first().map(|d| d.id))
}

pub(crate) struct CleanFeedState {
    /// SwiftUI `targetDisplayID`.
    target_display: Option<u64>,
    layout: FeedLayout,
    displays: Vec<FeedDisplay>,
    /// The display the borderless feed is on; `None` when off or windowed.
    on_display: Option<u64>,
    menu: CleanFeedMenu,
}

impl Default for CleanFeedState {
    fn default() -> Self {
        let defaults = crate::swift_defaults::shared();
        Self {
            target_display: defaults.int(DISPLAY_KEY).filter(|&id| id > 0).map(|id| id as u64),
            layout: defaults.string(LAYOUT_KEY).and_then(|raw| FeedLayout::from_raw(&raw)).unwrap_or_default(),
            displays: Vec::new(),
            on_display: None,
            menu: CleanFeedMenu::default(),
        }
    }
}

impl PhotoApp {
    /// Starts watching displays (SwiftUI's screen-parameters observer) and Compare.
    pub(super) fn start_clean_feed_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_clean_feed_displays(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(MONITOR_INTERVAL).await;
                if this.update_in(cx, |app, window, cx| app.refresh_clean_feed_displays(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Re-reads the displays, moves or closes the feed when its display changed, and updates
    /// the View menu.
    fn refresh_clean_feed_displays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A feed window closed by other means.
        if let Some(handle) = self.clean_feed_window
            && handle.is_active(cx).is_none()
        {
            self.clean_feed_window = None;
            self.structure.feed.on_display = None;
        }
        let main_display = window.display(cx).map(|d| d.id());
        let screens: Vec<(u64, (u32, u32))> = cx
            .displays()
            .into_iter()
            .filter(|d| Some(d.id()) != main_display)
            .map(|d| {
                let size = d.bounds().size;
                let (w, h): (f32, f32) = (size.width.into(), size.height.into());
                (d.id().into(), (w.round() as u32, h.round() as u32))
            })
            .collect();
        let unchanged = screens.len() == self.structure.feed.displays.len()
            && screens.iter().zip(&self.structure.feed.displays).all(|((id, size), d)| *id == d.id && *size == d.size);
        if !unchanged {
            // Names are only looked up when the displays change.
            let names = screen_names();
            let named: Vec<(u64, Option<String>, (u32, u32))> =
                screens.into_iter().map(|(id, size)| (id, names.get(&id).cloned(), size)).collect();
            let displays = name_displays(&named);
            self.structure.feed.displays = displays;
            if let Some(on) = self.structure.feed.on_display {
                match resolve_target(self.structure.feed.target_display, &self.structure.feed.displays) {
                    // Re-fit the feed (moved, resized or a different display).
                    Some(target) => {
                        self.close_clean_feed(cx);
                        self.open_clean_feed_on(target, cx);
                        if target != on {
                            self.status_message = tr!("Moved Clean Feed to another display").to_string();
                        }
                    }
                    None => {
                        self.close_clean_feed(cx);
                        self.status_message = tr!("External display disconnected — Clean Feed turned off").to_string();
                    }
                }
            }
        }
        self.sync_clean_feed_menu(cx);
    }

    fn sync_clean_feed_menu(&mut self, cx: &mut Context<Self>) {
        let st = &self.structure.feed;
        let menu = CleanFeedMenu {
            displays: st.displays.clone(),
            active_display: st.on_display,
            enabled: st.on_display.is_some(),
            layout: st.layout,
            presenting_comparison: self.mode == ViewMode::Compare,
        };
        if menu != st.menu {
            self.structure.feed.menu = menu.clone();
            cx.set_global(menu);
            cx.defer(crate::menus::refresh);
        }
    }

    /// ⇧⌘F (SwiftUI `toggleEnabled`): off when on, else on to the last-used display.
    pub(super) fn toggle_clean_feed_output(&mut self, cx: &mut Context<Self>) {
        // `on_display` is set before the window finishes opening, so a quick second press
        // turns the feed off instead of opening another window.
        if self.clean_feed_window.is_some() || self.structure.feed.on_display.is_some() {
            self.close_clean_feed(cx);
            self.status_message = tr!("Turned off Clean Feed").to_string();
        } else if let Some(target) = resolve_target(self.structure.feed.target_display, &self.structure.feed.displays) {
            self.open_clean_feed_on(target, cx);
        } else {
            self.status_message = tr!("Clean Feed needs an external display").to_string();
        }
        self.sync_clean_feed_menu(cx);
        cx.notify();
    }

    /// Develop's Clean Feed button: the feed on an external display, or a window on this one.
    pub(super) fn toggle_clean_feed_window(&mut self, cx: &mut Context<Self>) {
        if self.clean_feed_window.is_none()
            && self.structure.feed.on_display.is_none()
            && self.structure.feed.displays.is_empty()
        {
            self.open_clean_feed_windowed(cx);
            cx.notify();
        } else {
            self.toggle_clean_feed_output(cx);
        }
    }

    /// SwiftUI `selectDisplay(id:)` / Off.
    fn select_clean_feed_output(&mut self, display: Option<u64>, cx: &mut Context<Self>) {
        match display {
            None => {
                if self.clean_feed_window.is_some() {
                    self.close_clean_feed(cx);
                    self.status_message = tr!("Turned off Clean Feed").to_string();
                }
            }
            Some(id) => {
                if self.structure.feed.on_display != Some(id) {
                    self.close_clean_feed(cx);
                    self.open_clean_feed_on(id, cx);
                }
            }
        }
        self.sync_clean_feed_menu(cx);
        cx.notify();
    }

    fn set_clean_feed_layout(&mut self, layout: FeedLayout, cx: &mut Context<Self>) {
        self.structure.feed.layout = layout;
        let _ = crate::swift_defaults::shared().set_string(LAYOUT_KEY, layout.raw());
        self.sync_clean_feed_menu(cx);
        cx.notify();
    }

    /// Closes the feed window, borderless or windowed.
    pub(super) fn close_clean_feed(&mut self, cx: &mut Context<Self>) {
        self.structure.feed.on_display = None;
        if let Some(handle) = self.clean_feed_window.take() {
            let _ = handle.update(cx, |_, win, _| win.remove_window());
        }
    }

    /// Called by the feed window when it closes itself (Esc / ⌘W).
    pub(super) fn clean_feed_closed(&mut self, cx: &mut Context<Self>) {
        self.clean_feed_window = None;
        self.structure.feed.on_display = None;
        self.sync_clean_feed_menu(cx);
        cx.notify();
    }

    /// SwiftUI `CleanFeedPresenter.openFeed`: a borderless, non-activating window covering the
    /// display, which ignores the mouse.
    fn open_clean_feed_on(&mut self, display_id: u64, cx: &mut Context<Self>) {
        let Some(display) = cx.find_display(DisplayId::new(display_id)) else {
            return;
        };
        if self.structure.feed.target_display != Some(display_id) {
            self.structure.feed.target_display = Some(display_id);
            let _ = crate::swift_defaults::shared().set_int(DISPLAY_KEY, display_id as i64);
        }
        self.structure.feed.on_display = Some(display_id);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(display.bounds())),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        let app_entity = cx.entity();
        let open = cx.open_window(options, move |win, cx| {
            make_feed_window_passive(win);
            cx.new(|cx| CleanFeedWindow::new(app_entity, win, cx))
        });
        let name = self
            .structure
            .feed
            .displays
            .iter()
            .find(|d| d.id == display_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| tr!("the external display").to_string());
        self.status_message = tr!("Clean Feed is on %@", name);
        cx.spawn(async move |this, cx| match open.await {
            Ok(handle) => {
                let _ = this.update(cx, |app, cx| {
                    if app.structure.feed.on_display == Some(display_id) {
                        app.clean_feed_window = Some(handle);
                    } else {
                        let _ = handle.update(cx, |_, win, _| win.remove_window());
                    }
                    cx.notify();
                });
            }
            Err(err) => {
                let _ = this.update(cx, |app, cx| {
                    app.structure.feed.on_display = None;
                    app.status_message = tr!("Could not open Clean Feed: %@", err);
                    app.sync_clean_feed_menu(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// An ordinary window on the main display (no external display connected).
    fn open_clean_feed_windowed(&mut self, cx: &mut Context<Self>) {
        let app_entity = cx.entity();
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Clean Feed — Aagedal Photo Agent".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        let open = cx.open_window(options, move |win, cx| {
            win.set_window_title("Clean Feed — Aagedal Photo Agent");
            cx.new(|cx| CleanFeedWindow::new(app_entity, win, cx))
        });
        self.status_message =
            tr!("Opened Clean Feed in a window (connect a display for full-screen output; F fullscreen, I HUD)").to_string();
        cx.spawn(async move |this, cx| {
            if let Ok(handle) = open.await {
                let _ = this.update(cx, |app, cx| {
                    app.clean_feed_window = Some(handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Compare's two photos for the feed, in the feed's layout (SwiftUI
    /// `CleanFeedComparisonPresentation`), while Compare is open and the feed is on a display.
    pub(super) fn clean_feed_comparison(&self) -> Option<FeedComparison> {
        if self.mode != ViewMode::Compare {
            return None;
        }
        let visible = self.visible_indices();
        let select = self.compare_select_index.or_else(|| visible.first().copied());
        let candidate = self.compare_candidate_index.or_else(|| visible.get(1).copied()).or(select);
        let image = |idx: Option<usize>| {
            let entry = self.photos.get(idx?)?;
            self.preview_cache
                .get(&entry.path)
                .map(|(_, _, image)| image.clone())
                .or_else(|| self.thumbnails.get(&entry.path).map(|t| t.image.clone()))
        };
        Some(FeedComparison {
            left: image(select),
            right: image(candidate),
            layout: self.structure.feed.layout,
            wipe: self.compare_wipe_x.clamp(0.02, 0.98),
        })
    }
}

pub(crate) struct FeedComparison {
    left: Option<Arc<RenderImage>>,
    right: Option<Arc<RenderImage>>,
    layout: FeedLayout,
    wipe: f32,
}

impl FeedComparison {
    /// SwiftUI `CleanFeedComparisonGeometry`: halves with a 2 pt gap, or a full-frame wipe.
    pub(crate) fn render(self) -> AnyElement {
        let pane = |image: Option<Arc<RenderImage>>| match image {
            Some(image) => img(image).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            None => div().size_full().into_any_element(),
        };
        match self.layout {
            FeedLayout::SideBySide | FeedLayout::Stacked => div()
                .size_full()
                .flex()
                .when(self.layout == FeedLayout::Stacked, |d| d.flex_col())
                .gap(px(2.0))
                .child(div().flex_1().min_w_0().min_h_0().child(pane(self.left)))
                .child(div().flex_1().min_w_0().min_h_0().child(pane(self.right)))
                .into_any_element(),
            FeedLayout::Wipe => {
                let split = self.wipe;
                div()
                    .size_full()
                    .relative()
                    .child(div().absolute().inset_0().child(pane(self.left)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .left(relative(split))
                            .overflow_hidden()
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(relative(-split / (1.0 - split)))
                                    .w(relative(1.0 / (1.0 - split)))
                                    .child(pane(self.right)),
                            ),
                    )
                    .child(div().absolute().top_0().bottom_0().left(relative(split)).w(px(2.0)).bg(rgb(0xffffff)))
                    .into_any_element()
            }
        }
    }
}

/// Screen names by display id (`NSScreen.localizedName`).
#[cfg(target_os = "macos")]
fn screen_names() -> HashMap<u64, String> {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    let mut names = HashMap::new();
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: AppKit's NSScreen API on the main thread (this runs in a main-window update);
        // every returned object is checked for nil and read inside this pool.
        unsafe {
            let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
            if screens.is_null() {
                return;
            }
            let count: usize = msg_send![screens, count];
            let key = NSString::from_str("NSScreenNumber");
            for i in 0..count {
                let screen: *mut AnyObject = msg_send![screens, objectAtIndex: i];
                if screen.is_null() {
                    continue;
                }
                let description: *mut AnyObject = msg_send![screen, deviceDescription];
                if description.is_null() {
                    continue;
                }
                let number: *mut AnyObject = msg_send![description, objectForKey: &*key];
                let name: *mut NSString = msg_send![screen, localizedName];
                if number.is_null() || name.is_null() {
                    continue;
                }
                let id: u32 = msg_send![number, unsignedIntValue];
                names.insert(u64::from(id), (*name).to_string());
            }
        }
    });
    names
}

#[cfg(not(target_os = "macos"))]
fn screen_names() -> HashMap<u64, String> {
    HashMap::new()
}

/// SwiftUI `CleanFeedNSWindow`: borderless, above the menu bar, never key, ignores the mouse,
/// fixed on its display and left out of the Window menu.
#[cfg(target_os = "macos")]
fn make_feed_window_passive(window: &mut Window) {
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgRect {
        origin: CgPoint,
        size: CgSize,
    }
    // SAFETY: the layouts match CoreGraphics' CGPoint / CGSize / CGRect.
    unsafe impl Encode for CgPoint {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CgSize {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CgRect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[CgPoint::ENCODING, CgSize::ENCODING]);
    }

    /// `NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel`.
    const STYLE_MASK: usize = 1 << 7;
    /// `NSMainMenuWindowLevel + 1`.
    const LEVEL: isize = 25;
    /// `fullScreenPrimary | ignoresCycle | stationary`.
    const COLLECTION: usize = (1 << 7) | (1 << 6) | (1 << 4);

    window.set_native_titlebar_visibility(false);
    let ns_view = match HasWindowHandle::window_handle(&*window).ok().map(|h| h.as_raw()) {
        Some(RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr() as *mut AnyObject,
        _ => return,
    };
    // SAFETY: the view belongs to the window GPUI just created on the main thread; NSWindow's
    // documented setters, with the screen frame read from the window's own screen.
    unsafe {
        let ns_window: *mut AnyObject = msg_send![ns_view, window];
        if ns_window.is_null() {
            return;
        }
        let _: () = msg_send![ns_window, setStyleMask: STYLE_MASK];
        let _: () = msg_send![ns_window, setLevel: LEVEL];
        let _: () = msg_send![ns_window, setCollectionBehavior: COLLECTION];
        let _: () = msg_send![ns_window, setHasShadow: Bool::NO];
        let _: () = msg_send![ns_window, setOpaque: Bool::YES];
        let _: () = msg_send![ns_window, setIgnoresMouseEvents: Bool::YES];
        let _: () = msg_send![ns_window, setExcludedFromWindowsMenu: Bool::YES];
        let screen: *mut AnyObject = msg_send![ns_window, screen];
        if !screen.is_null() {
            let frame: CgRect = msg_send![screen, frame];
            let _: () = msg_send![ns_window, setFrame: frame, display: Bool::YES];
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn make_feed_window_passive(_window: &mut Window) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_named_like_swiftui() {
        let names = name_displays(&[
            (7, Some("LG UltraFine".into()), (2560, 1440)),
            (8, None, (1920, 1080)),
            (9, Some("LG UltraFine".into()), (3840, 2160)),
        ]);
        let names: Vec<&str> = names.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["LG UltraFine (2560×1440 #1)", "Display 2", "LG UltraFine (3840×2160 #2)"]);
    }

    #[test]
    fn target_prefers_the_saved_display_then_the_first() {
        let displays = name_displays(&[(7, Some("A".into()), (1, 1)), (8, Some("B".into()), (1, 1))]);
        assert_eq!(resolve_target(Some(8), &displays), Some(8));
        assert_eq!(resolve_target(Some(99), &displays), Some(7));
        assert_eq!(resolve_target(None, &[]), None);
    }

    #[test]
    fn layouts_use_swiftui_raw_values() {
        for layout in FeedLayout::ALL {
            assert_eq!(FeedLayout::from_raw(layout.raw()), Some(layout));
        }
        assert_eq!(FeedLayout::from_raw("sideBySide"), Some(FeedLayout::SideBySide));
        assert_eq!(FeedLayout::from_raw("diagonal"), None);
    }

    #[test]
    fn menu_disables_everything_without_an_external_display() {
        let toggle = MenuItem::action("Turn On Clean Feed", SelectCleanFeedOutput { display: None });
        let items = menu_items(&CleanFeedMenu::default(), toggle);
        let disabled = |item: &MenuItem| match item {
            MenuItem::Action { disabled, .. } => Some(*disabled),
            _ => None,
        };
        assert!(items.iter().filter_map(disabled).all(|d| d));
    }
}

