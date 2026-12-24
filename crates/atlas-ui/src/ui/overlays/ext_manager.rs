//! Extensions: the installed ones, those of the store, and a page about each.

use crate::app::ext::ExtAction;
use crate::app::App;
use crate::ui::icons::{icon, AtlasIcon};
use crate::ui::{kit, loading_spinner::loading_spinner, rem_px, text_input};
use atlas_model::ext_state::ExtManagerTab;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, FontWeight, KeyDownEvent, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{h_flex, v_flex, Icon, Sizable as _};
use std::path::PathBuf;
use std::rc::Rc;

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 540.0;
/// Of the dialog. The list runs through it, up to the edges.
const PADDING: f32 = 20.0;
const GROUP_RADIUS: f32 = 10.0;

/// Name, summary and picture of the extensions made by Atlas: their manifests are in
/// English, and their icons are line drawings meant for a larger size.
fn own(id: &str) -> Option<(&'static str, &'static str, AtlasIcon, u32)> {
    use kit::hue;
    Some(match id {
        "cloud" => ("ext_cloud", "ext_cloud_text", AtlasIcon::Cloud, hue::BLUE),
        "conversion-opus" => ("ext_opus", "ext_opus_text", AtlasIcon::Audio, hue::PINK),
        "conversion-pandoc" => (
            "ext_pandoc",
            "ext_pandoc_text",
            AtlasIcon::TextFile,
            hue::ORANGE,
        ),
        "icon-manager" => (
            "ext_icons",
            "ext_icons_text",
            AtlasIcon::Palette,
            hue::PURPLE,
        ),
        "media-thumbs" => (
            "ext_thumbnails",
            "ext_thumbnails_text",
            AtlasIcon::Image,
            hue::TEAL,
        ),
        _ => return None,
    })
}

fn own_command(id: &str) -> Option<&'static str> {
    Some(match id {
        "icon-manager.download-material" => "ext_icons_material",
        "icon-manager.download-catppuccin" => "ext_icons_catppuccin",
        "icon-manager.download-flow" => "ext_icons_flow",
        "icon-manager.download-theme" => "ext_icons_other",
        "icon-manager.select-theme" => "ext_icons_variant",
        "icon-manager.reset-default" => "ext_icons_reset",
        _ => return None,
    })
}

/// Whether the version in the store replaces the installed one.
fn is_newer(store: &str, installed: &str) -> bool {
    match (
        semver::Version::parse(store),
        semver::Version::parse(installed),
    ) {
        (Ok(store), Ok(installed)) => store > installed,
        _ => store != installed,
    }
}

enum Art {
    Glyph(AtlasIcon, u32),
    /// Drawn in the colour of the text, whatever the theme.
    Drawing(PathBuf),
    Picture(gpui::ImageSource),
}

impl Art {
    fn of_file(path: &PathBuf) -> Self {
        if path.extension().is_some_and(|extension| extension == "svg") {
            Self::Drawing(path.clone())
        } else {
            Self::Picture(path.clone().into())
        }
    }

    fn unknown() -> Self {
        Self::Glyph(AtlasIcon::PuzzlePiece, kit::hue::GRAY)
    }

    fn render(&self, size: f32, cx: &gpui::App) -> AnyElement {
        let corners = rem_px(size * 0.26);
        match self {
            Self::Glyph(glyph, hue) => kit::glyph_tile(*glyph, *hue, size).into_any_element(),
            Self::Drawing(path) => h_flex()
                .flex_none()
                .justify_center()
                .size(rem_px(size))
                .rounded(corners)
                .rounded_smoothing_ios()
                .bg(kit::ink(cx).pressed)
                .child(
                    gpui::svg()
                        .external_path(path.to_string_lossy().into_owned())
                        .size(rem_px(size * 0.7))
                        .text_color(kit::ink(cx).fg),
                )
                .into_any_element(),
            Self::Picture(source) => gpui::img(source.clone())
                .size(rem_px(size))
                .flex_none()
                .rounded(corners)
                .with_fallback(move || {
                    kit::glyph_tile(AtlasIcon::PuzzlePiece, kit::hue::GRAY, size).into_any_element()
                })
                .into_any_element(),
        }
    }
}

/// An extension as the sheet shows it, whether installed, in the store, or both.
struct Listing {
    id: String,
    name: String,
    summary: String,
    version: String,
    author: String,
    art: Art,
    /// Turned on or off; `None` until it is installed.
    enabled: Option<bool>,
    removable: bool,
    /// Address and digest of what the store has to offer: all of it, or a newer version.
    offer: Option<(String, String)>,
    /// What it can be asked to do from here.
    commands: Vec<(String, String)>,
}

impl App {
    fn listing(&self, id: &str) -> Option<Listing> {
        let local = self.ext_registry.get(id);
        let store = self.state.ext.remote.iter().flatten().find(|e| e.id == id);
        let own = own(id);
        let manifest = local.map(|extension| &extension.manifest);
        let (name, summary, version, author) = match (manifest, store) {
            (Some(m), _) => (&m.name, &m.description, &m.version, &m.author),
            (None, Some(s)) => (&s.name, &s.description, &s.latest_version, &s.author),
            (None, None) => return None,
        };
        let translated = |key: Option<&str>, text: &String| {
            key.map_or_else(|| text.clone(), |key| rust_i18n::t!(key).into_owned())
        };
        Some(Listing {
            id: id.to_owned(),
            name: translated(own.map(|own| own.0), name),
            summary: translated(own.map(|own| own.1), summary),
            version: version.clone(),
            author: if own.is_some() {
                "Atlas".to_owned()
            } else {
                author.clone()
            },
            art: if let Some((_, _, glyph, hue)) = own {
                Art::Glyph(glyph, hue)
            } else if let Some(path) = local.and_then(|extension| extension.icon.as_ref()) {
                Art::of_file(path)
            } else if let Some(url) = store.and_then(|store| store.icon_url.clone()) {
                Art::Picture(url.into())
            } else {
                Art::unknown()
            },
            enabled: local.map(|extension| extension.enabled),
            removable: local.is_some_and(|extension| !extension.builtin),
            offer: store
                .filter(|store| {
                    manifest.is_none_or(|m| is_newer(&store.latest_version, &m.version))
                })
                .map(|store| (store.download_url.clone(), store.sha256.clone())),
            commands: local
                .filter(|extension| extension.enabled)
                .into_iter()
                .flat_map(|extension| &extension.manifest.commands)
                .filter(|command| !command.thumbnail && !command.preview)
                .map(|command| {
                    let title = translated(own_command(&command.id), &command.title);
                    (command.id.clone(), title)
                })
                .collect(),
        })
    }

    /// Name of an extension in the user's language, as far as Atlas knows it.
    pub(crate) fn extension_name(&self, id: &str) -> String {
        self.listing(id)
            .map_or_else(|| id.to_owned(), |listing| listing.name)
    }

    pub(crate) fn close_ext_manager(&mut self) {
        self.state.ext.show_manager = false;
        self.state.ext.details = None;
        self.ext_manager_input = None;
    }

    fn show_ext_tab(&mut self, tab: ExtManagerTab, cx: &mut Context<Self>) {
        self.state.ext.manager_tab = tab;
        self.show_extension(None, cx);
        if tab == ExtManagerTab::Marketplace
            && self.state.ext.remote.is_none()
            && !self.state.ext.remote_loading
        {
            self.handle_ext_action(ExtAction::FetchRegistry);
        }
    }

    /// Open the page of an extension, or go back to the list.
    fn show_extension(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.state.ext.details = id;
        self.ext_manager_scroll.set_offset(gpui::Point::default());
        cx.notify();
    }

    fn handle_ext_manager_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" if self.state.ext.details.is_some() => self.show_extension(None, cx),
            "escape" => self.close_ext_manager(),
            "tab" if event.keystroke.modifiers.control => {
                let other = match self.state.ext.manager_tab {
                    ExtManagerTab::Installed => ExtManagerTab::Marketplace,
                    ExtManagerTab::Marketplace => ExtManagerTab::Installed,
                };
                self.show_ext_tab(other, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn render_ext_manager(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ext_manager_focus_handle(window, cx);
        let focus = self.overlay_focus(cx);
        let instant = self.still();
        let (ease, boost) = crate::app::scroll_smooth_params(self.state.settings.scroll_smoothness);
        self.ext_manager_scroll.set_smooth(ease, boost);

        let page = (self.state.ext.details.as_ref()).and_then(|id| self.listing(id));
        let depth = if page.is_some() { 1.0 } else { 0.0 };
        let depth = kit::glide("ext-page", depth, kit::SHEET, instant, window, cx);
        // Pages slide over one another: the list lies to the left of what it leads to.
        let (away, step) = if page.is_some() {
            (1.0 - depth, 28.0)
        } else {
            (depth, -28.0)
        };
        let header = self.render_ext_header(page.is_some(), instant, window, cx);
        let left = match &page {
            Some(listing) if listing.removable => {
                let id = listing.id.clone();
                Some(
                    Button::new("ext-uninstall")
                        .label(rust_i18n::t!("ext_uninstall").into_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.handle_ext_action(ExtAction::Uninstall(id.clone()));
                            this.show_extension(None, cx);
                        })),
                )
            }
            Some(_) => None,
            None => Some(
                Button::new("ext-install-file")
                    .label(rust_i18n::t!("ext_install_from_file").into_owned())
                    .on_click(cx.listener(|this, _, _, _| {
                        this.handle_ext_action(ExtAction::Install);
                    })),
            ),
        };
        let content = match &page {
            Some(listing) => self.render_ext_page(listing, instant, window, cx),
            None => self.render_ext_list(instant, window, cx),
        };
        let name = page.as_ref().map_or("list", |listing| listing.id.as_str());
        let name = gpui::SharedString::from(format!("ext-{name}"));
        let body = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .mx(rem_px(-PADDING))
            .child(
                v_flex()
                    .id(name)
                    .opacity((1.0 - away).clamp(0.0, 1.0))
                    .fade_out(kit::PAGE_EXIT)
                    .size_full()
                    .px(rem_px(PADDING))
                    .overflow_y_scroll()
                    .overflow_fade(kit::soft_ends(&self.ext_manager_scroll))
                    .track_scroll(&self.ext_manager_scroll)
                    .paint_offset(gpui::point(
                        rem_px(step * away).to_pixels(window.rem_size()),
                        px(0.0),
                    ))
                    .child(content),
            )
            .vertical_scrollbar(&self.ext_manager_scroll);

        let panel = kit::dialog("ext-manager", WIDTH, instant, window, cx)
            .h(rem_px(HEIGHT))
            .track_focus(&focus)
            .capture_key_down(cx.listener(Self::handle_ext_manager_key))
            .child(header)
            .child(body)
            .child(
                kit::dialog_buttons()
                    .child(h_flex().flex_1().children(left))
                    .child(
                        Button::new("ext-done")
                            .primary()
                            .label(rust_i18n::t!("ext_done").into_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_ext_manager();
                                cx.notify();
                            })),
                    ),
            );
        let view = cx.entity();
        self.overlay_scrim_custom(
            "scrim-ext-manager",
            view,
            Self::close_ext_manager,
            focus,
            panel.into_any_element(),
            cx,
        )
    }

    fn render_ext_header(
        &self,
        on_page: bool,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const TABS: [(ExtManagerTab, &str); 2] = [
            (ExtManagerTab::Installed, "ext_tab_installed"),
            (ExtManagerTab::Marketplace, "ext_tab_marketplace"),
        ];
        let current = self.state.ext.manager_tab;
        let selected = TABS
            .iter()
            .position(|(tab, _)| *tab == current)
            .unwrap_or(0);
        let header = h_flex().flex_none().h(rem_px(30.0));
        if on_page {
            return header
                .child(
                    Button::new("ext-back")
                        .ghost()
                        .icon(Icon::empty().path(AtlasIcon::CaretLeft.path()))
                        .label(rust_i18n::t!(TABS[selected].1).into_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.show_extension(None, cx))),
                )
                // The chevron, not the button around it, is what lines up with the page.
                .ml(rem_px(-12.0))
                .into_any_element();
        }
        let view = cx.entity();
        let tabs = kit::segmented(
            "ext-tabs",
            selected,
            TABS.iter()
                .map(|(_, key)| kit::Segment {
                    icon: None,
                    label: rust_i18n::t!(*key).into_owned().into(),
                })
                .collect(),
            kit::SegmentLabels::Always,
            instant,
            Rc::new(move |index, _, cx| {
                if let Some((tab, _)) = TABS.get(index) {
                    view.update(cx, |this, cx| this.show_ext_tab(*tab, cx));
                }
            }),
            window,
            cx,
        );
        let search = self.ext_manager_input.as_ref().map(|input| {
            text_input::bordered(input).cleanable(true).prefix(icon(
                AtlasIcon::Search,
                14.0,
                kit::ink(cx).muted,
            ))
        });
        header
            .child(div().flex_1().child(kit::dialog_title(
                rust_i18n::t!("ext_manager_title").into_owned(),
            )))
            .child(tabs)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .justify_end()
                    .child(div().w(rem_px(200.0)).min_w(px(0.0)).children(search)),
            )
            .into_any_element()
    }

    fn render_ext_list(
        &self,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &self.state.ext;
        let in_store = state.manager_tab == ExtManagerTab::Marketplace;
        if in_store && state.remote.is_none() {
            return if state.remote_loading {
                message(loading_spinner(kit::ink(cx).muted, !instant)).into_any_element()
            } else {
                message(kit::section_title(
                    rust_i18n::t!("ext_store_unreachable").into_owned(),
                ))
                .child(kit::dialog_text(
                    rust_i18n::t!("ext_store_unreachable_text").into_owned(),
                    cx,
                ))
                .child(
                    Button::new("ext-retry")
                        .mt(rem_px(12.0))
                        .label(rust_i18n::t!("transfers_retry").into_owned())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.handle_ext_action(ExtAction::FetchRegistry);
                            cx.notify();
                        })),
                )
                .into_any_element()
            };
        }
        let ids: Vec<&String> = if in_store {
            state.remote.iter().flatten().map(|e| &e.id).collect()
        } else {
            let shown = self.ext_registry.extensions.iter();
            shown
                .map(|e| &e.manifest)
                .filter(|manifest| !manifest.hidden)
                .map(|manifest| &manifest.id)
                .collect()
        };
        let query = self
            .ext_manager_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let found: Vec<Listing> = ids
            .into_iter()
            .filter_map(|id| self.listing(id))
            .filter(|e| {
                [&e.name, &e.summary, &e.id]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .collect();
        if found.is_empty() {
            let text = if !query.is_empty() {
                "palette_no_results"
            } else if in_store {
                "ext_no_remote"
            } else {
                "ext_no_installed"
            };
            let text = rust_i18n::t!(text).into_owned();
            return message(kit::dialog_text(text, cx)).into_any_element();
        }
        let shown = if in_store {
            state.marketplace_visible.max(40)
        } else {
            found.len()
        };
        let last = shown.min(found.len()) - 1;
        let rows: Vec<AnyElement> = found
            .iter()
            .take(shown)
            .enumerate()
            .map(|(index, listing)| {
                let ends = (index == 0, index == last);
                self.render_ext_row(listing, ends, instant, window, cx)
            })
            .collect();
        v_flex()
            .gap(rem_px(12.0))
            .child(kit::group(rows, cx))
            .when(found.len() > shown, |list| {
                list.child(
                    h_flex().justify_center().child(
                        Button::new("ext-load-more")
                            .label(rust_i18n::t!("ext_load_more").into_owned())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.ext.marketplace_visible = shown + 40;
                                cx.notify();
                            })),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_ext_row(
        &self,
        listing: &Listing,
        (first, last): (bool, bool),
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let control = if self.state.ext.busy.contains(&listing.id) {
            loading_spinner(ink.muted, !instant)
        } else if self.state.ext.manager_tab == ExtManagerTab::Installed {
            self.render_ext_switch(listing, instant, window, cx)
        } else if listing.offer.is_some() {
            self.render_ext_offer(listing, cx)
                .small()
                .into_any_element()
        } else {
            div()
                .text_size(rem_px(12.0))
                .text_color(ink.muted)
                .child(rust_i18n::t!("ext_here").into_owned())
                .into_any_element()
        };
        let id = listing.id.clone();
        let row = h_flex().id(SharedString::from(format!("ext-row-{id}")));
        kit::tab_stop(row, cx)
            .role(gpui::Role::Button)
            .aria_label(listing.name.clone())
            .h(rem_px(56.0))
            .px(rem_px(12.0))
            .gap(rem_px(12.0))
            .when(first, |row| row.rounded_t(rem_px(GROUP_RADIUS)))
            .when(last, |row| row.rounded_b(rem_px(GROUP_RADIUS)))
            .hover(move |row| row.bg(ink.hover))
            .on_click(cx.listener(move |this, _, _, cx| this.show_extension(Some(id.clone()), cx)))
            .child(listing.art.render(32.0, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .truncate()
                            .line_height(rem_px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(listing.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(rem_px(12.0))
                            .line_height(rem_px(16.0))
                            .text_color(ink.muted)
                            .child(listing.summary.clone()),
                    ),
            )
            // The control answers for itself: neither hover nor click reach the row.
            .child(div().flex_none().block_mouse_except_scroll().child(control))
            .child(icon(AtlasIcon::CaretRight, 12.0, ink.muted))
            .into_any_element()
    }

    fn render_ext_page(
        &self,
        listing: &Listing,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ink = kit::ink(cx);
        let version = rust_i18n::t!("ext_version", version = listing.version);
        let origin = if listing.author.is_empty() {
            version.into_owned()
        } else {
            format!("{version} · {}", listing.author)
        };
        let controls = h_flex().flex_none().gap(rem_px(12.0));
        let controls = if self.state.ext.busy.contains(&listing.id) {
            controls.child(loading_spinner(ink.muted, !instant))
        } else {
            controls
                .children(listing.offer.is_some().then(|| {
                    // One blue button at most: the one that closes the sheet.
                    self.render_ext_offer(listing, cx)
                }))
                .children(
                    (listing.enabled.is_some())
                        .then(|| self.render_ext_switch(listing, instant, window, cx)),
                )
        };
        let last = listing.commands.len().saturating_sub(1);
        let commands: Vec<AnyElement> = listing
            .commands
            .iter()
            .enumerate()
            .map(|(index, (command, title))| {
                let (id, command) = (listing.id.clone(), command.clone());
                let row = h_flex().id(SharedString::from(format!("ext-command-{command}")));
                kit::tab_stop(row, cx)
                    .role(gpui::Role::Button)
                    .aria_label(title.clone())
                    .h(rem_px(38.0))
                    .px(rem_px(12.0))
                    .when(index == 0, |row| row.rounded_t(rem_px(GROUP_RADIUS)))
                    .when(index == last, |row| row.rounded_b(rem_px(GROUP_RADIUS)))
                    .text_color(ink.accent)
                    .hover(move |row| row.bg(ink.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.handle_ext_action(ExtAction::Run {
                            ext_id: id.clone(),
                            cmd_id: command.clone(),
                        });
                        cx.notify();
                    }))
                    .child(div().min_w(px(0.0)).truncate().child(title.clone()))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .pt(rem_px(4.0))
            .gap(rem_px(18.0))
            .child(
                h_flex()
                    .gap(rem_px(16.0))
                    .child(listing.art.render(56.0, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(rem_px(2.0))
                            .child(
                                div()
                                    .text_size(rem_px(17.0))
                                    .line_height(rem_px(22.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(listing.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(rem_px(12.0))
                                    .line_height(rem_px(16.0))
                                    .text_color(ink.muted)
                                    .child(origin),
                            ),
                    )
                    .child(controls),
            )
            .when(!listing.summary.is_empty(), |page| {
                page.child(
                    div()
                        .line_height(rem_px(20.0))
                        .child(listing.summary.clone()),
                )
            })
            .when(!commands.is_empty(), |page| {
                page.child(kit::group(commands, cx))
            })
            .into_any_element()
    }

    fn render_ext_switch(
        &self,
        listing: &Listing,
        instant: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, enabled) = (listing.id.clone(), listing.enabled.unwrap_or(false));
        kit::switch(format!("ext-switch-{id}"), enabled, instant, window, cx)
            .aria_label(listing.name.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.handle_ext_action(ExtAction::SetEnabled {
                    id: id.clone(),
                    enabled: !enabled,
                });
                cx.notify();
            }))
            .into_any_element()
    }

    /// "Obtenir", or "Mettre à jour" when it is installed already.
    #[allow(clippy::unused_self)] // reason: reads better beside the other parts of the sheet
    fn render_ext_offer(&self, listing: &Listing, cx: &mut Context<Self>) -> Button {
        let id = listing.id.clone();
        let (download_url, sha256) = listing.offer.clone().unwrap_or_default();
        Button::new(SharedString::from(format!("ext-get-{id}")))
            .label(if listing.enabled.is_some() {
                rust_i18n::t!("ext_update").into_owned()
            } else {
                rust_i18n::t!("ext_install").into_owned()
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.handle_ext_action(ExtAction::InstallRemote {
                    id: id.clone(),
                    download_url: download_url.clone(),
                    sha256: sha256.clone(),
                });
                cx.notify();
            }))
    }
}

/// What the list says in its middle when it has nothing to show.
fn message(title: impl IntoElement) -> gpui::Div {
    v_flex()
        .h(rem_px(380.0))
        .items_center()
        .justify_center()
        .gap(rem_px(4.0))
        .child(title)
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn only_a_later_version_is_an_update() {
        assert!(is_newer("1.10.0", "1.9.3"));
        assert!(!is_newer("1.9.3", "1.10.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        // Versions that are not semantic can only be told apart.
        assert!(is_newer("0.3", "0.2"));
        assert!(!is_newer("0.2", "0.2"));
    }
}
