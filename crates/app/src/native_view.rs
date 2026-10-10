//! A native `AppKit` view placed directly beneath GPUI's view, so the sky can be
//! rendered with wgpu into its own `CAMetalLayer` while GPUI composites the
//! interface on top with a transparent background.
//!
//! The view hosts a layer it owns, rather than letting wgpu attach one, so its
//! geometry and scale stay correct even when the window starts occluded.

use std::ptr::NonNull;

use anyhow::{Context, Result, bail};
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView, NSWindowOrderingMode};
use objc2_quartz_core::{CAAutoresizingMask, CAMetalLayer};
use raw_window_handle::{
    AppKitDisplayHandle, AppKitWindowHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};

pub struct NativeSkyView {
    view: Retained<NSView>,
    layer: Retained<CAMetalLayer>,
}

impl NativeSkyView {
    pub fn install_below(window: &gpui::Window) -> Result<Self> {
        let main_thread =
            MainThreadMarker::new().context("windows are created on the main thread")?;
        let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window)
            .context("GPUI window has no native handle")?
            .as_raw()
        else {
            bail!("GPUI window is not an AppKit window");
        };
        // SAFETY: GPUI hands out a pointer to its live `NSView`, which outlives this call.
        let gpui_view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        // SAFETY: called on the main thread while the view hierarchy is not being mutated.
        let container =
            unsafe { gpui_view.superview() }.context("GPUI view is not attached to a window")?;
        let view = NSView::initWithFrame(NSView::alloc(main_thread), container.bounds());
        let layer = CAMetalLayer::new();

        layer.setAutoresizingMask(
            CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
        );
        layer.setContentsScale(f64::from(window.scale_factor()));
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        container.addSubview_positioned_relativeTo(
            &view,
            NSWindowOrderingMode::Below,
            Some(gpui_view),
        );

        Ok(Self { view, layer })
    }

    /// Keeps the layer's backing scale in step with the window's display.
    pub fn sync_scale(&self, scale_factor: f64) {
        if (self.layer.contentsScale() - scale_factor).abs() > f64::EPSILON {
            self.layer.setContentsScale(scale_factor);
        }
    }

    pub fn raw_handles(&self) -> (RawDisplayHandle, RawWindowHandle) {
        let view_pointer = NonNull::from(&*self.view).cast();

        (
            RawDisplayHandle::AppKit(AppKitDisplayHandle::new()),
            RawWindowHandle::AppKit(AppKitWindowHandle::new(view_pointer)),
        )
    }
}

impl Drop for NativeSkyView {
    fn drop(&mut self) {
        self.view.removeFromSuperview();
    }
}
