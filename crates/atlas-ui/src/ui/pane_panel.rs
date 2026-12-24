//! `FilePanel`: the view of one pane's files. It holds a weak handle back to `App` and
//! renders the pane by delegating to `App::render_pane`.
//!
//! It is cached: it must not observe every `App` repaint, which would invalidate every
//! pane on each notify and make window movement stutter.

use crate::app::{App as AtlasApp, PaneSignal};
use atlas_model::pane::TabId;
use gpui::prelude::*;
use gpui::{div, AnyView, Context, Entity, IntoElement, Render, WeakEntity, Window};
use gpui_component::ElementExt as _;

pub struct FilePanel {
    /// Weak handle to the orchestrator that owns `AppState`.
    app: WeakEntity<AtlasApp>,
    /// Stable identity of the pane this panel renders (also its layout-tree tile id).
    pub(crate) pane_id: TabId,
    content: Entity<PaneContentView>,
}

pub struct PaneContentView {
    app: WeakEntity<AtlasApp>,
    pane_id: TabId,
}

impl Render for PaneContentView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.app.clone();
        let pane_id = self.pane_id;
        crate::ui::current_bounds::current_bounds(move |bounds, window, cx| {
            crate::perf::count("render.pane_content");
            let _perf =
                crate::perf::span_detail("pane.content.render", || format!("pane={}", pane_id.0));
            let Some(app) = app.upgrade() else {
                return div().into_any_element();
            };
            app.update(cx, |app, cx| {
                // Column projection and virtualized contents must see the same
                // dimensions as their shell, including the first resize frame.
                if let Some(state) = app.state.tab_states.get_mut(&pane_id) {
                    state.last_pane_width = f32::from(bounds.size.width);
                    state.last_pane_height = f32::from(bounds.size.height);
                }
                app.render_pane(pane_id, window, cx)
            })
        })
        .into_any_element()
    }
}

impl FilePanel {
    /// `signal` must be pre-computed by the caller using the App context BEFORE
    /// `cx.new(|cx| FilePanel::new(...))` is called, because at that point the App
    /// entity is already leased and `app.update(cx, ...)` would double-borrow it.
    pub fn new(
        app: Entity<AtlasApp>,
        pane_id: TabId,
        signal: Entity<PaneSignal>,
        cx: &mut Context<Self>,
    ) -> Self {
        let content = cx.new(|cx| {
            cx.observe(&signal, |_, _, cx| cx.notify()).detach();
            PaneContentView {
                app: app.downgrade(),
                pane_id,
            }
        });
        Self {
            app: app.downgrade(),
            pane_id,
            content,
        }
    }
}

impl Render for FilePanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pane_id = self.pane_id;
        crate::perf::count("render.file_panel");
        let _perf = crate::perf::span_detail("file_panel.render", || format!("pane={}", pane_id.0));
        match self.app.upgrade() {
            Some(_app) => {
                let content = AnyView::from(self.content.clone());
                let bounds_app = self.app.clone();
                let panel = div()
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .child(content)
                    .on_prepaint_child(move |bounds, _window, cx| {
                        if let Some(app) = bounds_app.upgrade() {
                            let should_update = {
                                let app_ref = app.read(cx);
                                app_ref.state.tab_states.contains_key(&pane_id)
                                    && app_ref.pane_layout_bounds.get(&pane_id) != Some(&bounds)
                            };
                            if should_update {
                                app.update(cx, |app, _cx| {
                                    app.pane_layout_bounds.insert(pane_id, bounds);
                                });
                            }
                        }
                    });

                panel.into_any_element()
            }
            None => div().into_any_element(),
        }
    }
}
