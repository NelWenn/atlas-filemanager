# GPUI CE in Atlas

Source: https://github.com/gpui-ce/gpui-ce
Revision: `175ef66578817bf96b2e26b0cd568dd4f4793529` (pinned, September 2026).
Rust requirement: 1.95 or newer.

Atlas and its component fork resolve to the same `gpui-ce` package through the
root Cargo patches. Keep the revision aligned in both manifests. The previous
Zed checkout remains as reference material; it is no longer a runtime dependency.

## Atlas compatibility patches

- Paint-only offsets and scales: preserve final pane layout during split
  animations. Cached scene replay translates geometry, masks, layer bounds,
  backdrop filters and filter groups, and preserves surface opacity.
  `.scale(f)` covers the whole subtree (`Scene::scale_since`,
  `Window::with_paint_scale`), so a dialog or a menu grows as one piece.
- `.fade_out(duration)` on an element with an id: once it is no longer rendered, its
  last look is replayed from the previous scene and fades away
  (`Scene::fade_since`, `Window::with_exit_fade`). No closing state in the app.
- `App::set_window_appearance` on Windows: the DWM frame and backdrop follow the
  theme the app shows instead of the system setting.
- `gpui_render`'s build script takes the DirectX shaders of an earlier Windows build from
  `GPUI_RENDER_DXBC_DIR`, so that Windows can be built from another system; it refuses
  them when the HLSL changed since.
- `App::set_app_icon(Option<&Path>)` on Windows: every window, open or to come, shows the
  `.ico` the person chose instead of the icon in the program, large and small.
- On Windows, a window also says itself which app it belongs to (`System.AppUserModel.ID`) once
  `App::set_app_identity` was called: docks of others cannot ask the process.
- macOS: the window background uses a typed null `CGColor` (a debug assertion in
  objc2 aborted the image lab).
- Cached view replay retains input listeners and text layout data while moving.
- A cached view notified while the views around it are drawn is redrawn in that same
  frame: no other may follow (`WindowInvalidator::take_view`). On Windows the window is
  validated before a frame is drawn, so that one asked for meanwhile is not lost.
- The hover an element remembers for layout follows the one paint finds
  (`remember_hover`): a transition no longer runs for ever once the pointer has left the
  window from it.
- Windows: `WM_GETTITLEBARINFOEX` gives the window controls the app draws
  (`PlatformWindow::on_window_control_bounds`), so that snap layouts open under them.
- Bounded text layout reuse, plus allocation-free monochrome text truncation.
- Smooth wheel scrolling for tracked divs and virtual lists, preserving CE's
  axis filtering. Direct `set_offset` cancels a pending smooth scroll. Fractions
  of a notch (touchpads, free-spinning wheels) are only evened out, and on Windows
  a whole notch in the middle of them is not taken for a mouse wheel. They pull
  the content past its end and it comes back by itself (`ScrollHandle::stretch`);
  `offset` never leaves its limits.
- Opt-in layout region counts and `GPUI_FRAME_LOG` thresholded frame diagnostics.
  CE's profiler remains available for the detailed renderer/phase measurements.
- Workspace paths made explicit for use as a nested vendored dependency;
  AccessKit 0.24.1 matches the Windows adapter's dependency.

FastPaneShell and the optional monolithic pane chrome paint the child bounds
retained by Drawable during prepaint; no paint-time layout queries are needed.

## Application integration

Native `Animated`/`SpringConfig` retain sidebar and inspector state and allow
retargeting during motion. Inspector teardown follows solver completion; its
content retains a fixed width during the reveal. Reduced motion and direct
resizing jump to the target. Native Motion drives split progress and alternating
drag-hover pulses. Style transitions smooth hover feedback, and SpringAnimation
drives selection checkboxes. Glass surfaces use bounded 12 px backdrop blur and
smoothed corners. Tab drag sources use CE's `AnyDrag` API.

Atlas enumerates every embedded icon for CE's on-demand asset registry.

The component fork uses Palette channels/conversions and keeps its existing hex
color theme format through serde adapters. Its generic canvas prepaint helper is
named `on_prepaint_child` to distinguish it from CE's interactive callback.

Regression tests cover interrupted panel motion, reduced motion, bundled theme
loading/serialization, color channels, and translated cached-scene filters/masks.

The macOS-like look of buttons, checkboxes, inputs, sliders, key caps, menus,
popovers and tooltips lives in the component fork itself (`styled.rs`, `animation.rs`
and one file per component), so that every screen shares it.

## Validation

- Root `cargo test -p atlas-ui --lib --locked`: 55 passed.
- CE `cargo test --manifest-path vendor/gpui-ce/Cargo.toml -p gpui-ce --lib scene::tests --features test-support --target-dir target`: 15 passed.
- Root `cargo build -p atlas --locked`: passed on Windows / Rust 1.97.1.
- Desktop smoke test: complete icons, horizontal and vertical split open/close,
  separator resize, virtual-list scrolling, inspector entrance/exit, tab dragging,
  selection checkboxes and disabling motion. Temporary tabs/splits and motion
  preferences were restored after the test.

Only the Windows build and desktop were exercised here; other platform backends
have not received runtime validation in this migration.
