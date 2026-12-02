use std::ffi::c_void;

use core_graphics_types::geometry::CGSize;
use metal::foreign_types::ForeignType;
use metal::{
    DeviceRef, MTLPixelFormat, MetalDrawable, MetalDrawableRef, MetalLayer, MetalLayerRef,
};
use objc2::{msg_send, runtime::AnyObject};

/// Owns the CAMetalLayer attached to the lab window's AppKit view.
pub struct MacMetalLayerPresenter {
    layer: MetalLayer,
}

/// A retained drawable acquired from CAMetalLayer. It remains alive while a
/// command buffer presents it.
pub struct MacMetalDrawable {
    drawable: MetalDrawable,
}

impl MacMetalLayerPresenter {
    /// Attach a Metal layer to an AppKit view owned by the caller.
    ///
    /// # Safety
    /// `ns_view` must point to a live AppKit `NSView` on the main thread and
    /// must outlive this presenter. The caller is responsible for resizing the
    /// presenter when the view's backing pixel size changes.
    pub unsafe fn attach_to_ns_view(
        ns_view: *mut c_void,
        device: &DeviceRef,
        width_pixels: u32,
        height_pixels: u32,
        contents_scale: f64,
    ) -> Result<Self, MacMetalRenderError> {
        if width_pixels == 0 || height_pixels == 0 || contents_scale <= 0.0 {
            return Err(MacMetalRenderError::InvalidDrawableSize);
        }
        let layer = MetalLayer::new();
        layer.set_device(device);
        layer.set_pixel_format(MTLPixelFormat::BGRA8Unorm);
        layer.set_framebuffer_only(false);
        layer.set_display_sync_enabled(true);
        layer.set_maximum_drawable_count(3);
        layer.set_contents_scale(contents_scale);
        layer.set_drawable_size(CGSize::new(
            f64::from(width_pixels),
            f64::from(height_pixels),
        ));

        let view = ns_view.cast::<AnyObject>();
        let layer_object = (&*layer as *const MetalLayerRef)
            .cast_mut()
            .cast::<AnyObject>();
        // SAFETY: The caller guarantees this is a live NSView on the main
        // thread; NSView retains the layer when setLayer: is called.
        unsafe {
            let _: () = msg_send![view, setWantsLayer: objc2::runtime::Bool::YES];
            let _: () = msg_send![view, setLayer: layer_object];
        }

        Ok(Self { layer })
    }

    /// Update the drawable backing dimensions in physical pixels. Zero-sized
    /// minimization events are ignored and preserve the last valid size.
    pub fn resize(&self, width_pixels: u32, height_pixels: u32, contents_scale: f64) {
        if width_pixels == 0 || height_pixels == 0 || contents_scale <= 0.0 {
            return;
        }
        self.layer.set_contents_scale(contents_scale);
        self.layer.set_drawable_size(CGSize::new(
            f64::from(width_pixels),
            f64::from(height_pixels),
        ));
    }

    pub fn next_drawable(&self) -> Option<MacMetalDrawable> {
        let drawable = self.layer.next_drawable()?;
        let object = (drawable as *const MetalDrawableRef)
            .cast_mut()
            .cast::<AnyObject>();
        // SAFETY: CAMetalLayer returns an autoreleased drawable. Retain it
        // before the surrounding autorelease pool ends, then transfer the +1
        // reference to metal-rs' owning wrapper.
        let retained: *mut AnyObject = unsafe { msg_send![object, retain] };
        let retained = retained.cast::<metal::CAMetalDrawable>();
        let drawable = unsafe { MetalDrawable::from_ptr(retained) };
        Some(MacMetalDrawable { drawable })
    }
}

impl MacMetalDrawable {
    pub(super) fn texture(&self) -> &metal::TextureRef {
        self.drawable.texture()
    }

    pub(super) fn as_drawable_ref(&self) -> &MetalDrawableRef {
        &self.drawable
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MacMetalRenderError {
    InvalidDrawableSize,
}

impl std::fmt::Display for MacMetalRenderError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDrawableSize => formatter
                .write_str("CAMetalLayer requires non-zero physical dimensions and contents scale"),
        }
    }
}

impl std::error::Error for MacMetalRenderError {}
