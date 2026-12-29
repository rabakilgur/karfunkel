//! Shows mpv's swap chain beneath GPUI's content and blurs it behind panels.
//!
//! GPUI draws in the window's topmost composition target. This layer takes the other one, below it.

use anyhow::Result;
use windows::{
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl},
    System::DispatcherQueueController,
    UI::Composition::{
        CompositionEffectBrush, CompositionEffectSourceParameter, CompositionStretch, Compositor, ContainerVisual,
        Desktop::DesktopWindowTarget, RectangleClip, SpriteVisual,
    },
    Win32::{
        Foundation::{E_BOUNDS, HWND},
        Graphics::{
            Direct2D::{
                CLSID_D2D1GaussianBlur, Common::D2D1_BORDER_MODE_HARD, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
            },
            Dxgi::IDXGISwapChain1,
        },
        System::WinRT::{
            Composition::{ICompositorDesktopInterop, ICompositorInterop},
            CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            Graphics::Direct2D::{
                GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
            },
        },
    },
};
use windows_core::{GUID, HSTRING, Interface as _, PCWSTR, implement};
use windows_numerics::{Vector2, Vector3};

/// How far the blur reaches, in physical pixels.
const BLUR_DEVIATION: f32 = 24.;

/// An area whose video is blurred, in physical pixels of the client area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlurRegion {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub opacity: f32,
}

/// mpv's swap chain, kept alive by a reference of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct SwapChain(IDXGISwapChain1);

// SAFETY: DXGI counts references and answers queries on any thread, and nothing else is done with it.
unsafe impl Send for SwapChain {}

impl SwapChain {
    /// `None` if `address`, which comes from mpv's `display-swapchain` property, is zero.
    ///
    /// # Safety
    /// Any other `address` has to be a live `IDXGISwapChain`.
    pub unsafe fn from_address(address: i64) -> Option<Self> {
        let address = address as *mut core::ffi::c_void;
        // SAFETY: guaranteed by the caller. The borrow does not touch the reference count, the cast adds to it.
        unsafe { windows_core::IUnknown::from_raw_borrowed(&address) }?.cast().ok().map(Self)
    }
}

struct BlurVisual {
    visual: SpriteVisual,
    clip: RectangleClip,
    region: BlurRegion,
}

pub struct VideoLayer {
    compositor: Compositor,
    root: ContainerVisual,
    video: SpriteVisual,
    blur: CompositionEffectBrush,
    blurs: Vec<BlurVisual>,
    _target: DesktopWindowTarget,
    // The compositor needs a dispatcher queue on its thread for as long as it lives.
    _queue: DispatcherQueueController,
}

impl VideoLayer {
    /// Call on the thread that owns the window.
    pub fn new(hwnd: HWND) -> Result<Self> {
        // SAFETY: the options are fully initialized.
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?
        };
        let compositor = Compositor::new()?;
        // SAFETY: the window belongs to this thread, and its non-topmost target is free.
        let target = unsafe { compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2::one())?;
        target.SetRoot(&root)?;
        let video = compositor.CreateSpriteVisual()?;
        root.Children()?.InsertAtBottom(&video)?;

        let effect: IGraphicsEffect =
            GaussianBlur { source: CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))?.cast()? }
                .into();
        let blur = compositor.CreateEffectFactory(&effect)?.CreateBrush()?;
        blur.SetSourceParameter(&HSTRING::from("backdrop"), &compositor.CreateBackdropBrush()?)?;

        Ok(Self { compositor, root, video, blur, blurs: Vec::new(), _target: target, _queue: queue })
    }

    pub fn set_swap_chain(&self, swap_chain: &SwapChain) -> Result<()> {
        let interop = self.compositor.cast::<ICompositorInterop>()?;
        // SAFETY: the swap chain is alive and was made for composition.
        let surface = unsafe { interop.CreateCompositionSurfaceForSwapChain(&swap_chain.0)? };
        let brush = self.compositor.CreateSurfaceBrushWithSurface(&surface)?;
        // While mpv catches up with a new window size, the last frame is stretched to fit.
        brush.SetStretch(CompositionStretch::Fill)?;
        self.video.SetBrush(&brush)?;
        Ok(())
    }

    /// Sets the video's size in physical pixels.
    pub fn resize(&self, width: f32, height: f32) -> Result<()> {
        self.video.SetSize(Vector2::new(width, height))?;
        Ok(())
    }

    pub fn set_visible(&self, visible: bool) -> Result<()> {
        self.root.SetIsVisible(visible)?;
        Ok(())
    }

    /// Replaces the blurred areas. Cheap when nothing changed.
    pub fn set_blurs(&mut self, regions: &[BlurRegion]) -> Result<()> {
        while self.blurs.len() < regions.len() {
            let visual = self.compositor.CreateSpriteVisual()?;
            let clip = self.compositor.CreateRectangleClip()?;
            visual.SetBrush(&self.blur)?;
            visual.SetClip(&clip)?;
            self.root.Children()?.InsertAtTop(&visual)?;
            self.blurs.push(BlurVisual { visual, clip, region: BlurRegion::default() });
        }
        for (index, blur) in self.blurs.iter_mut().enumerate() {
            let region = regions.get(index).copied().unwrap_or_default();
            if blur.region == region {
                continue;
            }
            blur.region = region;
            blur.visual.SetOffset(Vector3::new(region.x, region.y, 0.))?;
            blur.visual.SetSize(Vector2::new(region.width, region.height))?;
            blur.visual.SetOpacity(region.opacity)?;
            blur.clip.SetRight(region.width)?;
            blur.clip.SetBottom(region.height)?;
            let radius = Vector2::new(region.radius, region.radius);
            blur.clip.SetTopLeftRadius(radius)?;
            blur.clip.SetTopRightRadius(radius)?;
            blur.clip.SetBottomLeftRadius(radius)?;
            blur.clip.SetBottomRightRadius(radius)?;
        }
        Ok(())
    }
}

/// Direct2D's Gaussian blur, described the way the compositor wants it.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlur {
    source: IGraphicsEffectSource,
}

impl IGraphicsEffectSource_Impl for GaussianBlur_Impl {}

impl IGraphicsEffect_Impl for GaussianBlur_Impl {
    fn Name(&self) -> windows_core::Result<HSTRING> {
        Ok(HSTRING::from("blur"))
    }

    fn SetName(&self, _name: &HSTRING) -> windows_core::Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlur_Impl {
    fn GetEffectId(&self) -> windows_core::Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> windows_core::Result<()> {
        // Nothing is animated through the effect.
        Err(E_BOUNDS.into())
    }

    fn GetPropertyCount(&self) -> windows_core::Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> windows_core::Result<IPropertyValue> {
        match index {
            0 => PropertyValue::CreateSingle(BLUR_DEVIATION),
            1 => PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32),
            2 => PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD.0 as u32),
            _ => return Err(E_BOUNDS.into()),
        }?
        .cast()
    }

    fn GetSource(&self, index: u32) -> windows_core::Result<IGraphicsEffectSource> {
        if index == 0 { Ok(self.source.clone()) } else { Err(E_BOUNDS.into()) }
    }

    fn GetSourceCount(&self) -> windows_core::Result<u32> {
        Ok(1)
    }
}
