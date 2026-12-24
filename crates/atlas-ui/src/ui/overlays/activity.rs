//! What says that something is happening: notifications and transfers. They float in front
//! of everything in a view of their own, so that their motion redraws nothing else.

use crate::app::App;
use gpui::prelude::*;
use gpui::{deferred, div, AnyElement, Context, ScrollHandle, Task, WeakEntity, Window};
use std::time::Duration;

/// Byte counts are read again this often; their bar glides in between.
const TICK: Duration = Duration::from_millis(250);

pub(crate) struct Activity {
    app: WeakEntity<App>,
    /// Transfers have shrunk to a round button.
    pub(crate) reduced: bool,
    pub(super) scroll: ScrollHandle,
    tick: Option<Task<()>>,
}

impl Activity {
    /// Draw again shortly: workers report their progress without a word to the window.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TICK).await;
                let _ = this.update(cx, |this, cx| {
                    this.tick = None;
                    cx.notify();
                });
            }));
        }
    }
}

impl Render for Activity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let instant = app.read(cx).still();
        if app.read(cx).transfers_running() {
            self.look_again(cx);
        }
        let toasts = super::toasts::render_toasts(&app, instant, window, cx);
        let transfers = self.render_transfers(&app, instant, window, cx);
        deferred(
            div()
                .absolute()
                .inset_0()
                .children(transfers)
                .children(toasts),
        )
        .into_any_element()
    }
}

impl App {
    fn transfers_running(&self) -> bool {
        #[cfg(feature = "provider-host")]
        let cloud = self
            .state
            .cloud
            .followed
            .values()
            .any(|transfer| transfer.ended.is_none());
        #[cfg(not(feature = "provider-host"))]
        let cloud = false;
        cloud || !self.state.ops.active_ops.is_empty()
    }

    /// The layer of notifications and transfers, while there are any.
    pub(super) fn render_activity(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        #[cfg(feature = "provider-host")]
        let followed = !self.state.cloud.followed.is_empty();
        #[cfg(not(feature = "provider-host"))]
        let followed = false;
        if !followed
            && self.state.ops.active_ops.is_empty()
            && self.state.ops.ended.is_empty()
            && self.state.overlay.op_errors.is_empty()
        {
            self.activity = None;
            return None;
        }
        if self.activity.is_none() {
            let app = cx.weak_entity();
            self.activity = Some(cx.new(|_| Activity {
                app,
                reduced: false,
                scroll: ScrollHandle::new(),
                tick: None,
            }));
        }
        self.activity.clone().map(IntoElement::into_any_element)
    }
}
