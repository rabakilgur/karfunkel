use std::{
    ffi::{c_int, c_void},
    ptr,
};

use anyhow::Result;

use super::{Mpv, api, check, ffi};

/// Draws an instance's video into memory. The instance needs `vo=libmpv`.
pub struct SoftwareRenderer<'a> {
    context: *mut c_void,
    // Boxed twice: C gets a thin pointer to the inner box.
    _on_update: Box<Box<dyn Fn() + Send + Sync + 'a>>,
    _mpv: &'a Mpv,
}

unsafe extern "C" fn updated(callback: *mut c_void) {
    // SAFETY: `callback` is the box that the renderer keeps alive until the context is freed.
    unsafe { (*callback.cast::<Box<dyn Fn() + Send + Sync>>())() }
}

impl<'a> SoftwareRenderer<'a> {
    /// `on_update` runs on any thread when a new frame may be ready. It must not call mpv.
    pub fn new(mpv: &'a Mpv, on_update: impl Fn() + Send + Sync + 'a) -> Result<Self> {
        let mut context = ptr::null_mut();
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_PARAM_API_TYPE, data: c"sw".as_ptr().cast_mut().cast() },
            ffi::RenderParam { kind: 0, data: ptr::null_mut() },
        ];
        // SAFETY: the parameter list is terminated and the instance outlives the context.
        check(unsafe { (api().render_context_create)(&mut context, mpv.handle, params.as_mut_ptr()) })?;
        let mut on_update: Box<Box<dyn Fn() + Send + Sync + 'a>> = Box::new(Box::new(on_update));
        // SAFETY: the box stays at its address until the context is freed in `drop`.
        unsafe {
            (api().render_context_set_update_callback)(context, Some(updated), ptr::from_mut(&mut *on_update).cast())
        };
        Ok(Self { context, _on_update: on_update, _mpv: mpv })
    }

    /// Whether a new frame is waiting.
    pub fn has_frame(&self) -> bool {
        // SAFETY: the context is live.
        unsafe { (api().render_context_update)(self.context) & ffi::RENDER_UPDATE_FRAME != 0 }
    }

    /// Draws the current frame as tightly packed BGRA. The fourth byte is undefined.
    pub fn render(&self, width: u32, height: u32, pixels: &mut [u8]) -> Result<()> {
        let mut stride = width as usize * 4;
        assert!(pixels.len() >= stride * height as usize, "the buffer is too small for the frame");
        let mut size = [width as c_int, height as c_int];
        let mut params = [
            ffi::RenderParam { kind: ffi::RENDER_PARAM_SW_SIZE, data: size.as_mut_ptr().cast() },
            ffi::RenderParam { kind: ffi::RENDER_PARAM_SW_FORMAT, data: c"bgr0".as_ptr().cast_mut().cast() },
            ffi::RenderParam { kind: ffi::RENDER_PARAM_SW_STRIDE, data: ptr::from_mut(&mut stride).cast() },
            ffi::RenderParam { kind: ffi::RENDER_PARAM_SW_POINTER, data: pixels.as_mut_ptr().cast() },
            ffi::RenderParam { kind: 0, data: ptr::null_mut() },
        ];
        // SAFETY: the buffer holds `height` rows of `stride` bytes, and the list is terminated.
        check(unsafe { (api().render_context_render)(self.context, params.as_mut_ptr()) })
    }
}

impl Drop for SoftwareRenderer<'_> {
    fn drop(&mut self) {
        // SAFETY: the context is live; freeing it also ends the callbacks.
        unsafe { (api().render_context_free)(self.context) }
    }
}
