//! Right-click menus, built as data so each surface can list SwiftUI's entries in SwiftUI's
//! order (see `context_menus.rs`), plus the small name prompt several of them open (SwiftUI's
//! "New Subfolder…", "Rename…" alerts with a text field).

use super::*;
use std::rc::Rc;

/// Runs a menu item.
pub(crate) type MenuHandler = Rc<dyn Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>)>;

/// One row of a context menu.
#[derive(Clone)]
pub(crate) enum CtxItem {
    Action {
        label: SharedString,
        /// The key that runs the same command, from the shortcut profile.
        shortcut: Option<String>,
        enabled: bool,
        destructive: bool,
        checked: bool,
        handler: MenuHandler,
    },
    Submenu {
        label: SharedString,
        enabled: bool,
        items: Vec<CtxItem>,
    },
    Separator,
}

impl CtxItem {
    pub(crate) fn action(
        label: impl Into<SharedString>,
        handler: impl Fn(&mut PhotoApp, &mut Window, &mut Context<PhotoApp>) + 'static,
    ) -> Self {
        CtxItem::Action {
            label: label.into(),
            shortcut: None,
            enabled: true,
            destructive: false,
            checked: false,
            handler: Rc::new(handler),
        }
    }

    pub(crate) fn submenu(label: impl Into<SharedString>, items: Vec<CtxItem>) -> Self {
        CtxItem::Submenu { enabled: !items.is_empty(), label: label.into(), items }
    }

    pub(crate) fn enabled(mut self, on: bool) -> Self {
        match &mut self {
            CtxItem::Action { enabled, .. } | CtxItem::Submenu { enabled, .. } => *enabled = on,
            CtxItem::Separator => {}
        }
        self
    }

    pub(crate) fn destructive(mut self) -> Self {
        if let CtxItem::Action { destructive, .. } = &mut self {
            *destructive = true;
        }
        self
    }

    pub(crate) fn checked(mut self, on: bool) -> Self {
        if let CtxItem::Action { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub(crate) fn shortcut(mut self, label: Option<String>) -> Self {
        if let CtxItem::Action { shortcut, .. } = &mut self {
            *shortcut = label.filter(|l| !l.is_empty());
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn label(&self) -> Option<&str> {
        match self {
            CtxItem::Action { label, .. } | CtxItem::Submenu { label, .. } => Some(label.as_ref()),
            CtxItem::Separator => None,
        }
    }
}

/// Drops leading, trailing and doubled separators (sections that ended up empty).
pub(crate) fn tidy(items: Vec<CtxItem>) -> Vec<CtxItem> {
    let mut out: Vec<CtxItem> = Vec::with_capacity(items.len());
    for item in items {
        if matches!(item, CtxItem::Separator)
            && (out.is_empty() || matches!(out.last(), Some(CtxItem::Separator)))
        {
            continue;
        }
        out.push(item);
    }
    while matches!(out.last(), Some(CtxItem::Separator)) {
        out.pop();
    }
    out
}

/// An open context menu.
#[derive(Clone)]
pub(crate) struct ContextMenu {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) items: Vec<CtxItem>,
    pub(crate) open_submenu: Option<usize>,
}

const MENU_WIDTH: f32 = 252.0;
const ROW_HEIGHT: f32 = 22.0;

/// A text prompt: SwiftUI's alerts with a name field ("New Subfolder", "Rename").
pub(crate) struct NamePrompt {
    pub(crate) title: SharedString,
    pub(crate) message: SharedString,
    pub(crate) confirm: SharedString,
    pub(crate) on_confirm: Rc<dyn Fn(&mut PhotoApp, String, &mut Window, &mut Context<PhotoApp>)>,
}

impl PhotoApp {
    /// Opens a context menu at `position` (window coordinates), kept on screen.
    pub(crate) fn open_context_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<CtxItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = tidy(items);
        if items.is_empty() {
            return;
        }
        let vp = window.viewport_size();
        let (vp_w, vp_h): (f32, f32) = (vp.width.into(), vp.height.into());
        let height = items
            .iter()
            .map(|i| if matches!(i, CtxItem::Separator) { 9.0 } else { ROW_HEIGHT })
            .sum::<f32>()
            + 12.0;
        let (raw_x, raw_y): (f32, f32) = (position.x.into(), position.y.into());
        self.active_input = None;
        self.context_menu = Some(ContextMenu {
            x: raw_x.clamp(8.0, (vp_w - MENU_WIDTH - 8.0).max(8.0)),
            y: raw_y.clamp(8.0, (vp_h - height - 8.0).max(8.0)),
            items,
            open_submenu: None,
        });
        cx.notify();
    }

    fn run_context_item(&mut self, handler: MenuHandler, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        handler(self, window, cx);
        cx.notify();
    }

    fn render_menu_rows(
        &self,
        items: &[CtxItem],
        id_base: usize,
        open_submenu: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        items
            .iter()
            .enumerate()
            .map(|(i, item)| match item {
                CtxItem::Separator => {
                    div().my(px(4.0)).h(px(1.0)).w_full().bg(rgb(BORDER_SUBTLE)).into_any_element()
                }
                CtxItem::Action { label, shortcut, enabled, destructive, checked, handler } => {
                    let handler = handler.clone();
                    let enabled = *enabled;
                    let top_level = id_base == 0;
                    div()
                        .id(ElementId::NamedInteger("ctx-item".into(), (id_base + i) as u64))
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(if !enabled {
                            rgb(TEXT_MUTED)
                        } else if *destructive {
                            rgb(0xfca5a5)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .when(enabled, |row| {
                            row.cursor_pointer()
                                .hover(|s| s.bg(if *destructive { rgb(0x4c1d24) } else { rgb(ACCENT_BLUE) }))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.run_context_item(handler.clone(), window, cx);
                                }))
                        })
                        .when(top_level, |row| {
                            row.on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                                if *hovered
                                    && let Some(menu) = app.context_menu.as_mut()
                                    && menu.open_submenu.is_some()
                                {
                                    menu.open_submenu = None;
                                    cx.notify();
                                }
                            }))
                        })
                        .child(div().w(px(10.0)).child(if *checked { "✓" } else { "" }))
                        .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(label.clone()))
                        .children(
                            shortcut
                                .clone()
                                .map(|s| div().text_color(rgb(TEXT_MUTED)).child(s)),
                        )
                        .into_any_element()
                }
                CtxItem::Submenu { label, enabled, items } => {
                    let enabled = *enabled;
                    let open = enabled && open_submenu == Some(i) && id_base == 0;
                    let sub_rows = if open { self.render_menu_rows(items, 1000 * (i + 1), None, cx) } else { Vec::new() };
                    div()
                        .id(ElementId::NamedInteger("ctx-sub".into(), (id_base + i) as u64))
                        .relative()
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(if enabled { rgb(TEXT_PRIMARY) } else { rgb(TEXT_MUTED) })
                        .when(open, |row| row.bg(rgb(ACCENT_BLUE)))
                        .when(enabled, |row| {
                            row.cursor_pointer().on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                                if *hovered
                                    && let Some(menu) = app.context_menu.as_mut()
                                    && menu.open_submenu != Some(i)
                                {
                                    menu.open_submenu = Some(i);
                                    cx.notify();
                                }
                            }))
                        })
                        .child(div().w(px(10.0)))
                        .child(div().flex_1().child(label.clone()))
                        .child(div().text_color(rgb(TEXT_MUTED)).child("▸"))
                        .when(open, |row| {
                            row.child(
                                div()
                                    .id(ElementId::NamedInteger("ctx-sub-panel".into(), i as u64))
                                    .absolute()
                                    .left(px(MENU_WIDTH - 14.0))
                                    .top(px(-6.0))
                                    .w(px(MENU_WIDTH - 40.0))
                                    .p_1p5()
                                    .rounded_md()
                                    .bg(rgb(0x222227))
                                    .border_1()
                                    .border_color(rgb(0x454552))
                                    .shadow_lg()
                                    .flex()
                                    .flex_col()
                                    .children(sub_rows),
                            )
                        })
                        .into_any_element()
                }
            })
            .collect()
    }

    pub(super) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let menu = self.context_menu.as_ref()?;
        let rows = self.render_menu_rows(&menu.items, 0, menu.open_submenu, cx);
        Some(
            div()
                .id("ctx-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|app, _, _, cx| {
                        app.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("ctx-menu-panel")
                        .absolute()
                        .left(px(menu.x))
                        .top(px(menu.y))
                        .w(px(MENU_WIDTH))
                        .p_1p5()
                        .rounded_md()
                        .bg(rgb(0x222227))
                        .border_1()
                        .border_color(rgb(0x454552))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .children(rows),
                ),
        )
    }

    // -----------------------------------------------------------------------
    // Name prompt
    // -----------------------------------------------------------------------

    pub(crate) fn open_name_prompt(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        initial: &str,
        confirm: impl Into<SharedString>,
        on_confirm: impl Fn(&mut PhotoApp, String, &mut Window, &mut Context<PhotoApp>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.structure.name_prompt = Some(NamePrompt {
            title: title.into(),
            message: message.into(),
            confirm: confirm.into(),
            on_confirm: Rc::new(on_confirm),
        });
        self.structure.name_prompt_buf = TextFieldBuffer::single_line(initial);
        self.structure.name_prompt_buf.select_all();
        self.active_input = Some(InputFieldId::NamePrompt);
        cx.notify();
    }

    pub(super) fn submit_name_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.structure.name_prompt_buf.value.trim().to_string();
        let Some(prompt) = self.structure.name_prompt.take() else {
            return;
        };
        self.active_input = None;
        if !name.is_empty() {
            (prompt.on_confirm)(self, name, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn cancel_name_prompt(&mut self, cx: &mut Context<Self>) {
        if self.structure.name_prompt.take().is_some() {
            if self.active_input == Some(InputFieldId::NamePrompt) {
                self.active_input = None;
            }
            cx.notify();
        }
    }

    pub(super) fn render_name_prompt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let prompt = self.structure.name_prompt.as_ref()?;
        let button = |id: &'static str, label: SharedString, primary: bool| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .bg(if primary { rgb(ACCENT_BLUE) } else { rgb(0x34343c) })
                .text_color(rgb(TEXT_PRIMARY))
                .child(label)
        };
        Some(
            div()
                .id("name-prompt-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x09090b99))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("name-prompt")
                        .w(px(340.0))
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(0x232329))
                        .border_1()
                        .border_color(rgb(0x3a3a44))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .child(prompt.title.clone()),
                        )
                        .when(!prompt.message.is_empty(), |c| {
                            c.child(div().text_xs().text_color(rgb(TEXT_SECONDARY)).child(prompt.message.clone()))
                        })
                        .child(self.render_text_box(
                            InputFieldId::NamePrompt,
                            &self.structure.name_prompt_buf,
                            tr!("Name"),
                            false,
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .child(button("name-prompt-cancel", tr!("Cancel").into(), false).on_click(
                                    cx.listener(|app, _, _, cx| app.cancel_name_prompt(cx)),
                                ))
                                .child(button("name-prompt-ok", prompt.confirm.clone(), true).on_click(
                                    cx.listener(|app, _, window, cx| app.submit_name_prompt(window, cx)),
                                )),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_drops_empty_sections() {
        let noop = |_: &mut PhotoApp, _: &mut Window, _: &mut Context<PhotoApp>| {};
        let items = vec![
            CtxItem::Separator,
            CtxItem::action("Open", noop),
            CtxItem::Separator,
            CtxItem::Separator,
            CtxItem::action("Delete", noop).destructive(),
            CtxItem::Separator,
        ];
        let tidied = tidy(items);
        let labels: Vec<Option<&str>> = tidied.iter().map(|i| i.label()).collect();
        assert_eq!(labels, [Some("Open"), None, Some("Delete")]);
    }
}
