//! Direct2D surfaces: one process-wide Direct2D and DirectWrite factory, and
//! per window a device context drawing into a flip-model swap chain. Mica
//! windows present a premultiplied composition swap chain through
//! DirectComposition so the backdrop shows through; every other window (and
//! Mica when it is unavailable) uses an opaque HWND swap chain.
#![allow(unsafe_code)]

use std::{
    cell::{Cell, RefCell},
    sync::OnceLock,
};

use windows::{
    core::{Interface, HRESULT},
    Win32::{
        Foundation::{D2DERR_RECREATE_TARGET, HMODULE, HWND, RECT},
        Graphics::{
            Direct2D::{
                Common::{
                    D2D1_ALPHA_MODE, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED,
                    D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
                },
                D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
                D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
                D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
                D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_MULTI_THREADED,
            },
            Direct3D::{
                D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN,
                D3D_DRIVER_TYPE_WARP,
            },
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_CREATE_DEVICE_FLAG,
                D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, D3D11_SDK_VERSION,
            },
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget,
                IDCompositionVisual,
            },
            DirectWrite::{DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED},
            Dwm::{
                DwmExtendFrameIntoClientArea, DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_NONE,
                DWMSBT_TRANSIENTWINDOW, DWM_SYSTEMBACKDROP_TYPE,
            },
            Dxgi::{
                Common::{
                    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_PREMULTIPLIED,
                    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
                },
                IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIDevice3, IDXGIFactory2,
                IDXGISurface, IDXGISwapChain1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT,
                DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Gdi::InvalidateRect,
        },
        UI::{
            Controls::MARGINS,
            WindowsAndMessaging::{
                DestroyWindow, GetClientRect, KillTimer, SetTimer, WINDOW_EX_STYLE,
                WS_EX_NOREDIRECTIONBITMAP,
            },
        },
    },
};

use crate::{
    fluent,
    look::{self, Look, Material, SurfaceKind, SysState},
    screen_render,
};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// What shows behind the window's content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// DWM Mica behind a premultiplied composition swap chain.
    Mica,
    /// DWM Acrylic (also the base of Relay glass) behind a composition swap chain.
    Acrylic,
    /// An opaque HWND swap chain painted from the tokens.
    Opaque,
}

impl Backdrop {
    /// Presented through DirectComposition, so a backdrop can show through.
    pub fn is_composition(self) -> bool {
        self != Backdrop::Opaque
    }
}

/// The DWM system backdrop that draws `m` (Solid asks for none).
pub fn dwm_type(m: Material) -> DWM_SYSTEMBACKDROP_TYPE {
    match m {
        Material::Mica => DWMSBT_MAINWINDOW,
        Material::Acrylic | Material::RelayGlass => DWMSBT_TRANSIENTWINDOW,
        Material::Solid => DWMSBT_NONE,
    }
}

/// A composition backdrop only when it is wanted, DWM accepted it and the
/// DirectComposition swap chain was built; otherwise opaque.
pub fn choose(want: Backdrop, dwm_ok: bool, dcomp_ok: bool) -> Backdrop {
    match want {
        Backdrop::Mica | Backdrop::Acrylic if dwm_ok && dcomp_ok => want,
        _ => Backdrop::Opaque,
    }
}

/// A 0xRRGGBB token colour with straight alpha 0..=1.
pub fn color(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    #[cfg(test)]
    USED.with(|u| {
        if let Some(v) = u.borrow_mut().as_mut() {
            v.push((rgb, alpha));
        }
    });
    let ch = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r: ch(16),
        g: ch(8),
        b: ch(0),
        a: alpha,
    }
}

type Factories = (ID2D1Factory1, IDWriteFactory);

static FACTORIES: OnceLock<Result<Factories, String>> = OnceLock::new();

/// The factories, or why they cannot be made (Direct2D missing entirely).
fn try_factories() -> Result<&'static Factories, String> {
    FACTORIES
        .get_or_init(|| {
            // SAFETY: plain factory creation. Multi-threaded and shared,
            // because windows on different threads use the same factories.
            unsafe {
                let d2d: ID2D1Factory1 =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).map_err(err)?;
                let dwrite: IDWriteFactory =
                    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(err)?;
                Ok((d2d, dwrite))
            }
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The process-wide Direct2D and DirectWrite factories. Call only once a
/// `Surface` exists, which proves they could be made.
pub fn factories() -> &'static Factories {
    try_factories().expect("Direct2D factories")
}

/// A driver's own worker threads hold about 4 MB of private memory, so a GPU is asked to start none. Frame times
/// measured the same either way. WARP, which does all its drawing on threads, keeps them.
fn flags(adapter: Option<&IDXGIAdapter>, driver: D3D_DRIVER_TYPE) -> D3D11_CREATE_DEVICE_FLAG {
    let software = driver == D3D_DRIVER_TYPE_WARP
        || adapter.is_some_and(|a| {
            // SAFETY: plain query on a live adapter.
            a.cast::<IDXGIAdapter1>()
                .and_then(|a| unsafe { a.GetDesc1() })
                .is_ok_and(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0)
        });
    if software {
        D3D11_CREATE_DEVICE_BGRA_SUPPORT
    } else {
        D3D11_CREATE_DEVICE_BGRA_SUPPORT
            | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS
    }
}

/// A BGRA D3D11 device: the window's own GPU, else the default GPU, else
/// WARP (software; also what a GPU-less CI runner gets).
fn device(hwnd: HWND) -> Result<ID3D11Device, String> {
    let mut tries: Vec<(Option<IDXGIAdapter>, D3D_DRIVER_TYPE)> = Vec::new();
    if let Some(adapter) = screen_render::adapter_for_window(hwnd) {
        // An explicit adapter needs the UNKNOWN driver type.
        tries.push((Some(adapter), D3D_DRIVER_TYPE_UNKNOWN));
    }
    tries.push((None, D3D_DRIVER_TYPE_HARDWARE));
    tries.push((None, D3D_DRIVER_TYPE_WARP));
    let mut last = String::from("no D3D11 device");
    for (adapter, driver) in tries {
        let mut device = None;
        // SAFETY: device creation with owned out-params.
        let r = unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                driver,
                HMODULE::default(),
                flags(adapter.as_ref(), driver),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        match (r, device) {
            (Ok(()), Some(d)) => return Ok(d),
            (Err(e), _) => last = err(e),
            (Ok(()), None) => {}
        }
    }
    Err(last)
}

/// DirectComposition objects that keep the composition swap chain on screen.
struct Composition {
    _device: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

/// Everything that dies with the GPU device.
struct Gfx {
    dc: ID2D1DeviceContext,
    /// The back buffer as a D2D target; made lazily, dropped before resizing.
    target: Option<ID2D1Bitmap1>,
    swap: IDXGISwapChain1,
    _comp: Option<Composition>,
    alpha: D2D1_ALPHA_MODE,
}

fn swap_desc(size: (u32, u32), mica: bool) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: size.0,
        Height: size.1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: if mica {
            DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL
        } else {
            DXGI_SWAP_EFFECT_FLIP_DISCARD
        },
        AlphaMode: if mica {
            DXGI_ALPHA_MODE_PREMULTIPLIED
        } else {
            DXGI_ALPHA_MODE_IGNORE
        },
        ..Default::default()
    }
}

/// A composition swap chain shown through one DirectComposition visual.
fn composition(
    hwnd: HWND,
    d3d: &ID3D11Device,
    dxgi: &IDXGIDevice,
    factory: &IDXGIFactory2,
    size: (u32, u32),
) -> Result<(IDXGISwapChain1, Composition), String> {
    // SAFETY: COM calls on objects owned here; the target is our own window.
    unsafe {
        let swap = factory
            .CreateSwapChainForComposition(d3d, &swap_desc(size, true), None)
            .map_err(err)?;
        let device: IDCompositionDevice = DCompositionCreateDevice(dxgi).map_err(err)?;
        // Not topmost: child controls (the search EDIT) draw above it.
        let target = device.CreateTargetForHwnd(hwnd, false).map_err(err)?;
        let visual = device.CreateVisual().map_err(err)?;
        visual.SetContent(&swap).map_err(err)?;
        target.SetRoot(&visual).map_err(err)?;
        device.Commit().map_err(err)?;
        let comp = Composition {
            _device: device,
            _target: target,
            _visual: visual,
        };
        Ok((swap, comp))
    }
}

/// The GPU objects every window on a thread shares: making a D3D11 and a
/// Direct2D device costs far more than a swap chain, so only the first
/// window pays for it.
#[derive(Clone)]
struct Shared {
    d3d: ID3D11Device,
    dxgi: IDXGIDevice,
    d2d: ID2D1Device,
    factory: IDXGIFactory2,
}

thread_local! {
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
    /// The 64x64 grain tile, a device resource: dropped with the shared device.
    static GRAIN: RefCell<Option<ID2D1Bitmap1>> = const { RefCell::new(None) };
    /// Surfaces alive on this thread (they hold the shared device).
    static LIVE: Cell<usize> = const { Cell::new(0) };
    /// Runs when the last surface on this thread goes (set on the UI thread).
    static ON_IDLE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// What `release_if_unused` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    Released,
    /// A surface still draws with the device.
    Busy,
    /// There was no device.
    Nothing,
}

/// `f` runs on this thread each time its last surface is dropped (the tray
/// schedules `release_if_unused` from it). It must not make or drop
/// surfaces.
pub fn set_on_idle(f: Box<dyn Fn()>) {
    ON_IDLE.with(|c| *c.borrow_mut() = Some(f));
}

/// The thread's shared device, made on first use (on `hwnd`'s GPU).
fn shared(hwnd: HWND) -> Result<Shared, String> {
    if let Some(s) = SHARED.with(|c| c.borrow().clone()) {
        return Ok(s);
    }
    let (d2d_factory, _) = try_factories()?;
    let d3d = device(hwnd)?;
    // SAFETY: COM calls on objects owned here.
    let s = unsafe {
        let dxgi: IDXGIDevice = d3d.cast().map_err(err)?;
        let d2d = d2d_factory.CreateDevice(&dxgi).map_err(err)?;
        let factory: IDXGIFactory2 = dxgi.GetAdapter().map_err(err)?.GetParent().map_err(err)?;
        Shared {
            d3d,
            dxgi,
            d2d,
            factory,
        }
    };
    SHARED.with(|c| *c.borrow_mut() = Some(s.clone()));
    Ok(s)
}

/// Drops the thread's shared device once no surface uses it, so an idle
/// tray does not keep the GPU driver's memory (tens of MB of private
/// bytes); the next window makes a new one.
pub fn release_if_unused() -> Release {
    if LIVE.with(Cell::get) > 0 {
        return Release::Busy;
    }
    GRAIN.with(|g| *g.borrow_mut() = None);
    crate::still::forget();
    match SHARED.with(|c| c.borrow_mut().take()) {
        Some(_) => Release::Released,
        None => Release::Nothing,
    }
}

/// As many bytes of pictures as a resize may leave behind before they are handed back.
const LEFT_BEHIND: usize = 64 << 20;
/// How long a window has kept the pictures it has before its device lets go of everything else, in ms.
const AT_REST_MS: u32 = 1000;
/// This timer has a callback of its own, so no window sees it.
const REST_TIMER: usize = 0x5245_5354;

/// The graphics driver keeps the memory of pictures that are gone until it is told to let go. That takes 0.5 to 2 ms,
/// so it is done every few steps of a resize, and once when the window has come to rest.
fn let_go() {
    SHARED.with(|c| {
        if let Some(s) = c.borrow().as_ref() {
            // SAFETY: calls on the live device of this thread between two frames; they free what no frame of the last
            // half second used, and change no state.
            unsafe {
                // Direct2D keeps up to 128 MB of old textures for itself, and the driver those that Direct2D let go.
                s.d2d.ClearResources(500);
                if let Ok(d) = s.dxgi.cast::<IDXGIDevice3>() {
                    d.Trim();
                }
            }
        }
    });
    crate::still::let_go();
}

unsafe extern "system" fn at_rest(hwnd: HWND, _: u32, id: usize, _: u32) {
    // SAFETY: the timer of our own window that called this.
    let _ = unsafe { KillTimer(Some(hwnd), id) };
    let_go();
}

/// Forgets the shared device if the GPU removed or reset it, so the next
/// surface (re)build makes a new one; other windows follow on their own
/// next device-loss error.
fn drop_shared_if_lost() {
    SHARED.with(|c| {
        let mut g = c.borrow_mut();
        // SAFETY: plain query on a live device.
        if g.as_ref()
            .is_some_and(|s| unsafe { s.d3d.GetDeviceRemovedReason() }.is_err())
        {
            *g = None;
            GRAIN.with(|g| *g.borrow_mut() = None);
            crate::still::forget();
        }
    });
}

/// Builds the context and the swap chain for `want` on the shared device.
fn build(hwnd: HWND, want: Backdrop, size: (u32, u32)) -> Result<(Gfx, Backdrop), String> {
    let Shared {
        d3d,
        dxgi,
        d2d,
        factory,
    } = shared(hwnd)?;
    // SAFETY: COM calls on objects owned here, for our own window.
    unsafe {
        let dc = d2d
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
            .map_err(err)?;
        let mut comp = None;
        if want.is_composition() {
            // A glass-capable window is always on the composition path, whatever the transparency setting
            // is now: the window style cannot change later, and a toggle must not rebuild the window. The
            // backdrop starts as none; `Surface::sync_material` sets the real one before the first frame.
            let dwm_ok =
                fluent::sys_cached().dwm_backdrop_ok && fluent::set_backdrop(hwnd, DWMSBT_NONE);
            let built = if dwm_ok {
                composition(hwnd, &d3d, &dxgi, &factory, size).ok()
            } else {
                None
            };
            if choose(want, dwm_ok, built.is_some()) == want {
                comp = built;
            } else if dwm_ok {
                // A backdrop would only show in the title bar over an opaque client.
                fluent::set_backdrop(hwnd, DWMSBT_AUTO);
            }
        }
        let (swap, comp, backdrop, alpha) = match comp {
            Some((swap, comp)) => (swap, Some(comp), want, D2D1_ALPHA_MODE_PREMULTIPLIED),
            None => {
                let swap = factory
                    .CreateSwapChainForHwnd(&d3d, hwnd, &swap_desc(size, false), None, None)
                    .map_err(err)?;
                (swap, None, Backdrop::Opaque, D2D1_ALPHA_MODE_IGNORE)
            }
        };
        let gfx = Gfx {
            dc,
            target: None,
            swap,
            _comp: comp,
            alpha,
        };
        Ok((gfx, backdrop))
    }
}

fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    // SAFETY: reads our own window's client rect.
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    (
        (r.right - r.left).max(1) as u32,
        (r.bottom - r.top).max(1) as u32,
    )
}

/// The device-loss errors after which the whole device is rebuilt.
fn lost(code: HRESULT) -> bool {
    code == D2DERR_RECREATE_TARGET
        || code == DXGI_ERROR_DEVICE_REMOVED
        || code == DXGI_ERROR_DEVICE_RESET
}

/// One window's Direct2D drawing surface. Use it from the window's thread.
pub struct Surface {
    hwnd: HWND,
    want: Backdrop,
    backdrop: Backdrop,
    /// Which surface this is, for the material rules and the ground behind it.
    kind: SurfaceKind,
    /// The material drawn behind the content now; Solid on the HWND path.
    material: Material,
    size: (u32, u32),
    /// None after device loss or a failed resize; rebuilt by the next `draw`.
    gfx: Option<Gfx>,
}

impl Surface {
    /// A surface for `hwnd`: Mica when wanted and available, else opaque.
    /// Err only when nothing can draw at all (no Direct2D, not even WARP).
    pub fn new(hwnd: HWND, want: Backdrop, kind: SurfaceKind) -> Result<Surface, String> {
        let size = client_size(hwnd);
        let (gfx, backdrop) = build(hwnd, want, size).inspect_err(|_| after_failed_build())?;
        LIVE.with(|n| n.set(n.get() + 1));
        Ok(Surface {
            hwnd,
            want,
            backdrop,
            kind,
            material: Material::Solid,
            size,
            gfx: Some(gfx),
        })
    }

    pub fn kind(&self) -> SurfaceKind {
        self.kind
    }

    /// The material behind the content right now.
    pub fn material(&self) -> Material {
        self.material
    }

    /// Whether the backdrop shows through the content layer (anything but Solid).
    pub fn translucent(&self) -> bool {
        self.material != Material::Solid
    }

    /// Brings the DWM backdrop in line with the look and the system state. Called before every frame; it
    /// changes nothing unless the answer changed, and it never recreates the window. A surface on the HWND
    /// path is always Solid, and a backdrop DWM refuses is a downgrade to Solid.
    pub fn sync_material(&mut self, look: Look, sys: SysState) {
        let want = if self.backdrop.is_composition() {
            look::material_for(self.kind, look, sys)
        } else {
            Material::Solid
        };
        if want == self.material {
            return;
        }
        if self.backdrop.is_composition() && !fluent::set_backdrop(self.hwnd, dwm_type(want)) {
            fluent::set_backdrop(self.hwnd, DWMSBT_NONE);
            self.material = Material::Solid;
            return;
        }
        self.material = want;
    }

    /// What the surface actually got (Mica can fall back to opaque).
    pub fn backdrop(&self) -> Backdrop {
        self.backdrop
    }

    /// Resizes the back buffers (call on WM_SIZE, then draw).
    pub fn resize(&mut self, w: u32, h: u32) {
        let size = (w.max(1), h.max(1));
        if size == self.size {
            return;
        }
        self.size = size;
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        // SAFETY: the D2D target is released before ResizeBuffers, as DXGI
        // requires (no outstanding back-buffer references).
        let r = unsafe {
            gfx.dc.SetTarget(None);
            gfx.target = None;
            gfx.swap.ResizeBuffers(
                0,
                size.0,
                size.1,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        };
        if r.is_err() {
            // Rebuilt at the new size by the next draw.
            self.gfx = None;
        }
    }

    /// Draws one frame with `f` and presents it. After device loss the
    /// device is rebuilt and the window invalidated, and Ok is returned so
    /// the caller simply repaints.
    pub fn draw(&mut self, f: impl FnOnce(&ID2D1DeviceContext)) -> Result<(), String> {
        if self.gfx.is_none() {
            // Lost earlier (e.g. a failed resize): rebuild and still draw
            // this frame, so WM_SIZE paints in the same message.
            self.rebuild()?;
        }
        match self.frame(f) {
            Ok(()) => Ok(()),
            Err(e) if lost(e.code()) => self.rebuild(),
            Err(e) => Err(err(e)),
        }
    }

    fn frame(&mut self, f: impl FnOnce(&ID2D1DeviceContext)) -> windows::core::Result<()> {
        let Some(gfx) = self.gfx.as_mut() else {
            return Ok(());
        };
        // SAFETY: COM calls on this window's own device objects.
        unsafe {
            if gfx.target.is_none() {
                let surface: IDXGISurface = gfx.swap.GetBuffer(0)?;
                // 96 DPI: DIPs are pixels; the caller scales for the monitor.
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: gfx.alpha,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                };
                gfx.target = Some(gfx.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?);
            }
            if let Some(target) = &gfx.target {
                gfx.dc.SetTarget(target);
            }
            #[cfg(test)]
            let start = std::time::Instant::now();
            gfx.dc.BeginDraw();
            f(&gfx.dc);
            gfx.dc.EndDraw(None, None)?;
            #[cfg(test)]
            let drawn = std::time::Instant::now();
            // DXGI_STATUS_OCCLUDED (hidden window) is a success code.
            let shown = gfx.swap.Present(1, DXGI_PRESENT(0)).ok();
            match crate::still::made() {
                0 => {}
                LEFT_BEHIND.. => let_go(),
                _ => {
                    SetTimer(Some(self.hwnd), REST_TIMER, AT_REST_MS, Some(at_rest));
                }
            }
            #[cfg(test)]
            COST.with(|c| c.borrow_mut().push((drawn - start, drawn.elapsed())));
            shown
        }
    }

    fn rebuild(&mut self) -> Result<(), String> {
        // Release the old swap chain and DirectComposition target first: a
        // window can hold only one composition target.
        self.gfx = None;
        drop_shared_if_lost();
        let (gfx, backdrop) = build(self.hwnd, self.want, self.size)?;
        self.gfx = Some(gfx);
        self.backdrop = backdrop;
        // The new window state starts with no backdrop; the next frame syncs it.
        self.material = Material::Solid;
        // SAFETY: invalidates our own window so it repaints on the new device.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// How long each frame drew, and how long it then waited to be shown.
    pub(crate) static COST: std::cell::RefCell<Vec<(std::time::Duration, std::time::Duration)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The grain tile as a premultiplied white bitmap whose alpha is the tile's noise, made on first use and
/// reused for every frame until the shared device goes.
pub fn grain_bitmap(dc: &ID2D1DeviceContext) -> Option<ID2D1Bitmap1> {
    if let Some(b) = GRAIN.with(|g| g.borrow().clone()) {
        return Some(b);
    }
    let tile = look::grain_tile_64();
    let mut px = vec![0u8; 64 * 64 * 4];
    for (i, v) in tile.iter().enumerate() {
        px[i * 4..i * 4 + 4].fill(*v);
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    // SAFETY: `px` is 64 rows of 64 BGRA pixels, the size and pitch given; the bitmap copies it.
    let bmp = unsafe {
        dc.CreateBitmap(
            windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                width: 64,
                height: 64,
            },
            Some(px.as_ptr().cast()),
            64 * 4,
            &props,
        )
    }
    .ok()?;
    GRAIN.with(|g| *g.borrow_mut() = Some(bmp.clone()));
    Some(bmp)
}

/// Whether the grain tile is currently cached (tests).
#[cfg(test)]
pub(crate) fn grain_cached() -> bool {
    GRAIN.with(|g| g.borrow().is_some())
}

/// Runs the idle hook (the tray schedules the device's release).
fn notify_idle() {
    ON_IDLE.with(|c| {
        if let Some(f) = c.borrow().as_ref() {
            f();
        }
    });
}

/// A surface failed to build, possibly after making the shared device
/// (e.g. the swap chain was refused): with no surface left nothing else
/// would schedule its release.
fn after_failed_build() {
    if LIVE.with(Cell::get) == 0 && SHARED.with(|c| c.borrow().is_some()) {
        notify_idle();
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // The swap chain and context go first; then the count.
        self.gfx = None;
        let left = LIVE.with(|n| {
            n.set(n.get().saturating_sub(1));
            n.get()
        });
        if left == 0 {
            notify_idle();
        }
    }
}

/// A window and its surface from `make_window`.
pub struct Made {
    pub hwnd: HWND,
    pub surface: Surface,
    /// How long the (final) surface took to build.
    pub surface_ms: u128,
}

/// Creates a window with `create` (given the extra extended style it must
/// add) and then its surface. A Mica window has no redirection bitmap, but
/// an HWND swap chain needs one, so when Mica is unavailable (transparency
/// effects off, or it fell through while building) the window is destroyed
/// and remade plain with an opaque surface. On Mica the whole window
/// becomes DWM frame so the backdrop shows wherever the swap chain is
/// transparent. `create` must leave the window hidden and unregistered: a
/// discarded first attempt is simply destroyed.
pub fn make_window(
    want: Backdrop,
    kind: SurfaceKind,
    create: impl Fn(WINDOW_EX_STYLE) -> Result<HWND, String>,
) -> Result<Made, String> {
    // Glass-capable whenever DWM can draw backdrops, even with transparency off right now: the window
    // style is fixed at creation, and switching transparency on later must not rebuild the window.
    let glass = want.is_composition() && fluent::sys_cached().dwm_backdrop_ok;
    let first = if glass { want } else { Backdrop::Opaque };
    let ex = if glass {
        WS_EX_NOREDIRECTIONBITMAP
    } else {
        WINDOW_EX_STYLE::default()
    };
    let hwnd = create(ex)?;
    let t = std::time::Instant::now();
    match Surface::new(hwnd, first, kind) {
        Ok(surface) if surface.backdrop() == first => {
            if first.is_composition() {
                let m = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                // SAFETY: attribute call on the window made above.
                let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &m) };
            }
            Ok(Made {
                hwnd,
                surface,
                surface_ms: t.elapsed().as_millis(),
            })
        }
        other => {
            drop(other);
            // SAFETY: the window made above, not yet shown or registered.
            let _ = unsafe { DestroyWindow(hwnd) };
            if first.is_composition() {
                make_window(Backdrop::Opaque, kind, create)
            } else {
                Err("no Direct2D surface".into())
            }
        }
    }
}

#[cfg(test)]
use windows::{
    core::w,
    Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, RegisterClassW, WNDCLASSW, WS_POPUP,
        },
    },
};

#[cfg(test)]
unsafe extern "system" fn test_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: default handling for the test window's messages.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A hidden 200x100 popup (client area = window size) of a test class.
#[cfg(test)]
pub(crate) fn test_window() -> HWND {
    // SAFETY: registers a throwaway class (a second registration just
    // fails harmlessly) and creates a hidden window on this thread.
    unsafe {
        let instance = GetModuleHandleW(None).expect("module").into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(test_proc),
            hInstance: instance,
            lpszClassName: w!("RelayD2dTest"),
            ..Default::default()
        };
        RegisterClassW(&class);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("RelayD2dTest"),
            w!("d2d test"),
            WS_POPUP,
            0,
            0,
            200,
            100,
            None,
            None,
            Some(instance),
            None,
        )
        .expect("test window")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

    #[test]
    fn colour_converts_rgb_and_alpha() {
        let c = color(0x3651C5, 0.5);
        assert!(
            (c.r - 0x36 as f32 / 255.).abs() < 1e-6
                && (c.b - 0xC5 as f32 / 255.).abs() < 1e-6
                && c.a == 0.5
        );
    }

    #[test]
    fn acrylic_needs_both_dwm_and_dcomp() {
        assert_eq!(choose(Backdrop::Acrylic, true, true), Backdrop::Acrylic);
        assert_eq!(choose(Backdrop::Acrylic, false, true), Backdrop::Opaque);
        assert_eq!(choose(Backdrop::Acrylic, true, false), Backdrop::Opaque);
    }

    #[test]
    fn each_material_maps_to_its_dwm_backdrop() {
        use crate::look::Material;
        assert_eq!(dwm_type(Material::Mica), DWMSBT_MAINWINDOW);
        assert_eq!(dwm_type(Material::Acrylic), DWMSBT_TRANSIENTWINDOW);
        assert_eq!(dwm_type(Material::RelayGlass), DWMSBT_TRANSIENTWINDOW);
        assert_eq!(dwm_type(Material::Solid), DWMSBT_NONE);
    }

    #[cfg(windows)]
    #[test]
    fn toggling_transparency_keeps_the_same_window() {
        use crate::look::{Look, Material, SurfaceKind, SysState};
        use windows::Win32::UI::WindowsAndMessaging::IsWindow;
        let glass = SysState {
            dark: false,
            transparency_on: true,
            high_contrast: false,
            animations_on: true,
            dwm_backdrop_ok: true,
        };
        let solid = SysState {
            transparency_on: false,
            ..glass
        };
        let hwnd = test_window();
        let mut s = Surface::new(hwnd, Backdrop::Acrylic, SurfaceKind::Flyout).expect("surface");
        for (look, sys) in [
            (Look::Native, glass),
            (Look::Native, solid),
            (Look::Relay, glass),
            (Look::Relay, solid),
            (Look::Native, glass),
        ] {
            s.sync_material(look, sys);
            // SAFETY: our own test window.
            assert!(
                unsafe { IsWindow(Some(hwnd)) }.as_bool(),
                "a toggle never destroys the window"
            );
            if s.backdrop() == Backdrop::Opaque {
                // The test window has a redirection bitmap, so it is on the HWND path: always solid.
                assert_eq!(s.material(), Material::Solid);
            } else if sys.transparency_on {
                assert_ne!(s.material(), Material::Solid);
            } else {
                assert_eq!(s.material(), Material::Solid);
            }
        }
        drop(s);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_grain_brush_is_cached_with_the_device_and_dropped_with_it() {
        let hwnd = test_window();
        let mut s = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let mut first = None;
        let mut second = None;
        let _ = s.draw(|dc| {
            first = grain_bitmap(dc).map(|b| b.as_raw());
            second = grain_bitmap(dc).map(|b| b.as_raw());
        });
        assert!(first.is_some(), "the tile is made");
        assert_eq!(first, second, "and reused, not rebuilt per frame");
        assert!(grain_cached());
        drop(s);
        assert_eq!(release_if_unused(), Release::Released);
        assert!(!grain_cached(), "released with the device");
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    /// The graphics driver keeps the memory of every picture that is gone until it is told to let go: a window's edge
    /// dragged over 70 sizes left 285 MB.
    #[cfg(windows)]
    #[test]
    fn a_resize_hands_back_the_pictures_of_the_sizes_it_went_through() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, MSG, PM_REMOVE,
        };
        let hwnd = test_window();
        let mut s = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let mut most = 0;
        for w in 1000..1040 {
            s.resize(w, 800);
            s.draw(|dc| {
                let ground = crate::still::Ground {
                    size: (w, 800),
                    light: crate::frost::light(crate::frost::Mood::On, false),
                    dark: false,
                    s: 1.0,
                    soft: false,
                };
                crate::still::light(dc, ground, |_| {}).expect("ground");
            })
            .expect("frame");
            most = most.max(crate::still::made());
        }
        assert!(most < 72 << 20, "{} MB were never handed back", most >> 20);
        // At rest nothing is left, and no timer goes on running.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while crate::still::made() > 0 && std::time::Instant::now() < end {
            let mut m = MSG::default();
            // SAFETY: this thread's own message queue.
            unsafe {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(crate::still::made(), 0, "the last sizes stay for good");
        drop(s);
        assert_eq!(release_if_unused(), Release::Released);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn mica_needs_both_dwm_and_dcomp() {
        assert!(matches!(choose(Backdrop::Mica, true, true), Backdrop::Mica));
        assert!(matches!(
            choose(Backdrop::Mica, false, true),
            Backdrop::Opaque
        ));
        assert!(matches!(
            choose(Backdrop::Mica, true, false),
            Backdrop::Opaque
        ));
        assert!(matches!(
            choose(Backdrop::Opaque, true, true),
            Backdrop::Opaque
        ));
    }

    #[cfg(windows)]
    /// The driver's own worker threads hold about 4 MB of private memory, and the budget is 80 MB.
    #[cfg(windows)]
    #[test]
    fn only_a_gpu_is_asked_to_start_no_driver_threads() {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory4};
        let has = |adapter: Option<&IDXGIAdapter>, driver| {
            flags(adapter, driver).0
                & D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS.0
                != 0
        };
        assert!(has(None, D3D_DRIVER_TYPE_HARDWARE));
        assert!(!has(None, D3D_DRIVER_TYPE_WARP));
        // Without a GPU the window's own adapter is WARP too, asked for by name.
        // SAFETY: plain DXGI enumeration with owned results.
        let warp: IDXGIAdapter = unsafe {
            CreateDXGIFactory1::<IDXGIFactory4>()
                .and_then(|f| f.EnumWarpAdapter())
                .expect("WARP adapter")
        };
        assert!(!has(Some(&warp), D3D_DRIVER_TYPE_UNKNOWN));
    }

    #[test]
    fn windows_on_a_thread_share_one_device() {
        let device = || SHARED.with(|c| c.borrow().as_ref().map(|s| s.d3d.as_raw()));
        let (h1, h2) = (test_window(), test_window());
        let s1 = Surface::new(h1, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let first = device().expect("shared device made");
        let s2 = Surface::new(h2, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        assert_eq!(device(), Some(first), "the second window reuses it");
        drop((s1, s2));
        // SAFETY: our own test windows, made above on this thread.
        unsafe {
            let _ = DestroyWindow(h1);
            let _ = DestroyWindow(h2);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_shared_device_is_released_only_after_the_last_surface() {
        use std::rc::Rc;
        let made = || SHARED.with(|c| c.borrow().is_some());
        let idle = Rc::new(Cell::new(0));
        let seen = idle.clone();
        set_on_idle(Box::new(move || seen.set(seen.get() + 1)));
        assert_eq!(release_if_unused(), Release::Nothing, "no device yet");
        let (hwnd, h2) = (test_window(), test_window());
        let s1 = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let s2 = Surface::new(h2, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        assert!(made());
        assert_eq!(release_if_unused(), Release::Busy, "surfaces still draw");
        drop(s1);
        assert_eq!(idle.get(), 0, "one surface is still alive");
        drop(s2);
        assert_eq!(idle.get(), 1, "the last surface going tells the tray");
        assert_eq!(release_if_unused(), Release::Released);
        assert!(!made(), "released");
        assert_eq!(release_if_unused(), Release::Nothing);
        // The next surface makes a new one.
        let s = Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface again");
        assert!(made());
        drop(s);
        assert_eq!(idle.get(), 2);
        assert_eq!(release_if_unused(), Release::Released);
        // SAFETY: our own test windows, made above on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
            let _ = DestroyWindow(h2);
        }
    }

    /// A surface whose build failed after the shared device was made must
    /// still schedule the device's release (nothing else will).
    #[cfg(windows)]
    #[test]
    fn a_failed_build_with_no_surface_left_still_schedules_the_release() {
        use std::rc::Rc;
        let idle = Rc::new(Cell::new(0));
        let seen = idle.clone();
        set_on_idle(Box::new(move || seen.set(seen.get() + 1)));
        after_failed_build();
        assert_eq!(idle.get(), 0, "no device: nothing to release");
        let (h1, h2) = (test_window(), test_window());
        let s1 = Surface::new(h1, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        // A second swap chain on the same window is refused.
        assert!(Surface::new(h1, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow).is_err());
        assert_eq!(idle.get(), 0, "a surface still uses the device");
        drop(s1);
        assert_eq!(idle.get(), 1);
        assert_eq!(release_if_unused(), Release::Released);
        // The device made for a surface that then fails: told once.
        let s2 = Surface::new(h2, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
            .expect("surface");
        let held = s2.gfx.as_ref().map(|g| g.swap.clone());
        drop(s2);
        assert_eq!(idle.get(), 2);
        // h2 still has a swap chain (held above): the build fails after
        // the shared device was made again.
        assert!(Surface::new(h2, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow).is_err());
        assert_eq!(idle.get(), 3, "the failed build tells the tray");
        drop(held);
        assert_eq!(release_if_unused(), Release::Released);
        // SAFETY: our own test windows, made above on this thread.
        unsafe {
            let _ = DestroyWindow(h1);
            let _ = DestroyWindow(h2);
        }
    }

    #[cfg(windows)]
    #[test]
    fn draws_into_a_hidden_window_both_ways() {
        for want in [Backdrop::Opaque, Backdrop::Mica] {
            let hwnd = test_window();
            let mut s =
                Surface::new(hwnd, want, crate::look::SurfaceKind::MainWindow).expect("surface");
            println!("wanted {want:?}, got {:?}", s.backdrop());
            if want == Backdrop::Opaque {
                assert_eq!(s.backdrop(), Backdrop::Opaque);
            }
            // SAFETY: drawing calls between the surface's BeginDraw/EndDraw.
            let fill = |dc: &ID2D1DeviceContext| unsafe {
                dc.Clear(Some(&color(0x202020, 0.0)));
                let brush = dc
                    .CreateSolidColorBrush(&color(0x3651C5, 1.0), None)
                    .expect("brush");
                let r = D2D_RECT_F {
                    left: 10.0,
                    top: 10.0,
                    right: 60.0,
                    bottom: 40.0,
                };
                dc.FillRectangle(&r, &brush);
            };
            s.draw(fill).expect("first draw");
            s.resize(300, 150);
            s.draw(fill).expect("draw after resize");
            drop(s);
            // SAFETY: our own test window, made above on this thread.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

/// A Direct2D target with no window, on the WARP (software) device, whose pixels can be read back: the
/// renders that let tests and a person look at a surface without capturing any screen (plan Part 11,
/// ruling R11.2). Test builds only.
#[cfg(test)]
pub(crate) struct Offscreen {
    dc: ID2D1DeviceContext,
    target: ID2D1Bitmap1,
    read: ID2D1Bitmap1,
    size: (u32, u32),
    d3d: ID3D11Device,
}

#[cfg(test)]
impl Offscreen {
    pub(crate) fn new(w: u32, h: u32) -> Result<Offscreen, String> {
        Self::on(D3D_DRIVER_TYPE_WARP, w, h)
    }

    pub(crate) fn on(driver: D3D_DRIVER_TYPE, w: u32, h: u32) -> Result<Offscreen, String> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct2D::{
            Common::D2D_SIZE_U, D2D1_BITMAP_OPTIONS_CPU_READ,
        };
        // The grain tile and the kept pictures belong to the device that made them; this one has its own.
        GRAIN.with(|g| *g.borrow_mut() = None);
        crate::still::forget();
        let mut d3d = None;
        // SAFETY: device and resource creation with owned out-params; nothing here touches a window.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                flags(None, driver),
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )
            .map_err(err)?;
            let d3d: ID3D11Device = d3d.ok_or("no device")?;
            let dxgi: IDXGIDevice = d3d.cast().map_err(err)?;
            let (factory, _) = factories();
            let device: ID2D1Device = factory.CreateDevice(&dxgi).map_err(err)?;
            let dc = device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(err)?;
            let props = |options| D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: options,
                ..Default::default()
            };
            let size = D2D_SIZE_U {
                width: w,
                height: h,
            };
            let target = dc
                .CreateBitmap(size, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET))
                .map_err(err)?;
            let read = dc
                .CreateBitmap(
                    size,
                    None,
                    0,
                    &props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
                )
                .map_err(err)?;
            Ok(Offscreen {
                dc,
                target,
                read,
                size: (w, h),
                d3d,
            })
        }
    }

    /// Draws one frame and returns how long this thread needed for it, and how long until the GPU was done.
    pub(crate) fn time(
        &mut self,
        f: impl FnOnce(&ID2D1DeviceContext),
    ) -> (std::time::Duration, std::time::Duration) {
        use windows::Win32::Graphics::Direct3D11::{D3D11_QUERY_DESC, D3D11_QUERY_EVENT};
        let start = std::time::Instant::now();
        // SAFETY: drawing on our own target; the query belongs to this device.
        unsafe {
            self.dc.SetTarget(&self.target);
            self.dc.BeginDraw();
            f(&self.dc);
            self.dc.EndDraw(None, None).expect("frame");
            let cpu = start.elapsed();
            let gpu = self.d3d.GetImmediateContext().expect("context");
            let desc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            let mut done = None;
            self.d3d.CreateQuery(&desc, Some(&mut done)).expect("query");
            let done = done.expect("query");
            gpu.End(&done);
            gpu.Flush();
            let mut signalled = 0i32;
            while gpu
                .GetData(&done, Some((&raw mut signalled).cast()), 4, 0)
                .is_err()
                || signalled == 0
            {
                std::hint::spin_loop();
            }
            (cpu, start.elapsed())
        }
    }

    /// Draws one frame with `f` and returns its pixels: premultiplied BGRA, top row first.
    pub(crate) fn render(
        &mut self,
        f: impl FnOnce(&ID2D1DeviceContext),
    ) -> Result<Vec<u8>, String> {
        use windows::Win32::Graphics::Direct2D::D2D1_MAP_OPTIONS_READ;
        let (w, h) = self.size;
        // SAFETY: drawing on our own target, then a copy into our CPU-readable bitmap, mapped and
        // unmapped here; rows are copied within the mapped pitch.
        unsafe {
            self.dc.SetTarget(&self.target);
            self.dc.BeginDraw();
            f(&self.dc);
            self.dc.EndDraw(None, None).map_err(err)?;
            self.read
                .CopyFromBitmap(None, &self.target, None)
                .map_err(err)?;
            let m = self.read.Map(D2D1_MAP_OPTIONS_READ).map_err(err)?;
            let row = w as usize * 4;
            let mut out = Vec::with_capacity(row * h as usize);
            for y in 0..h as usize {
                let p = m.bits.add(y * m.pitch as usize);
                out.extend_from_slice(std::slice::from_raw_parts(p, row));
            }
            self.read.Unmap().map_err(err)?;
            Ok(out)
        }
    }
}

/// Where review renders go: `PB_SNAPSHOT_OUT`, else the git-ignored `local/test-pc/out/eyes/pc`.
#[cfg(test)]
pub(crate) fn eyes_dir() -> std::path::PathBuf {
    let dir = std::env::var_os("PB_SNAPSHOT_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/test-pc/out/eyes/pc")
        });
    std::fs::create_dir_all(&dir).expect("out dir");
    dir
}

/// Writes premultiplied BGRA pixels from [`Offscreen::render`] as an opaque PNG.
#[cfg(test)]
pub(crate) fn write_png(path: &std::path::Path, w: u32, h: u32, bgra: &[u8]) {
    let rgba: Vec<u8> = bgra
        .chunks(4)
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    let file = std::fs::File::create(path).expect("png file");
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .expect("png header")
        .write_image_data(&rgba)
        .expect("png data");
}

/// The pixels of a `w`-wide picture that differ enough between `a` and `b` to be seen.
#[cfg(test)]
pub(crate) fn seen_changes(a: &[u8], b: &[u8], w: i32) -> Vec<(i32, i32)> {
    a.chunks(4)
        .zip(b.chunks(4))
        .enumerate()
        .filter(|(_, (a, b))| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 4))
        .map(|(i, _)| (i as i32 % w, i as i32 / w))
        .collect()
}

// The colours brushes were asked for on this thread, while a test is looking.
#[cfg(test)]
thread_local!(static USED: std::cell::RefCell<Option<Vec<(u32, f32)>>> = const { std::cell::RefCell::new(None) });

/// Stand-ins for Windows' own high-contrast colours (by `GetSysColor` index), unlike any of Relay's.
#[cfg(test)]
pub(crate) fn test_system_colour(i: i32) -> u32 {
    // COLORREF order (0x00BBGGRR), as GetSysColor gives them: a black theme, each one step off a round value.
    match i {
        fluent::SYS_WINDOW => 0x0003_0201,
        fluent::SYS_BTNFACE => 0x0016_1514,
        fluent::SYS_WINDOWTEXT => 0x00FB_FCFD,
        fluent::SYS_GRAYTEXT => 0x003F_F23F,
        fluent::SYS_HIGHLIGHT => 0x00FF_EB1A,
        fluent::SYS_HIGHLIGHTTEXT => 0x0002_0100,
        _ => 0x00FF_00FF,
    }
}

/// Draws `paint` as in a high-contrast theme, writes `hc-{name}.png` and fails on any colour that is not one of
/// Windows' own, or is see-through.
#[cfg(test)]
pub(crate) fn assert_windows_colours(
    kind: crate::look::SurfaceKind,
    name: &str,
    (w, h): (u32, u32),
    paint: impl FnOnce(&mut fluent::Canvas, fluent::RectF),
) {
    assert_windows_colours_but(kind, name, (w, h), &[], paint);
}

/// As `assert_windows_colours`, for a picture that also holds `also`, which no theme may change.
#[cfg(test)]
pub(crate) fn assert_windows_colours_but(
    kind: crate::look::SurfaceKind,
    name: &str,
    (w, h): (u32, u32),
    also: &[u32],
    paint: impl FnOnce(&mut fluent::Canvas, fluent::RectF),
) {
    let shot = Shot {
        look: crate::look::Look::Relay,
        dark: false,
        high_contrast: true,
        s: 1.0,
    };
    let p = fluent::hc_palette(test_system_colour);
    let own = [
        p.bg,
        p.hover,
        p.stroke,
        p.text,
        p.text2,
        p.primary,
        p.on_primary,
    ];
    USED.with(|u| *u.borrow_mut() = Some(Vec::new()));
    let img = render_in(kind, shot, p, w, h, paint);
    let used = USED.with(|u| u.borrow_mut().take()).unwrap_or_default();
    write_png(&eyes_dir().join(format!("hc-{name}.png")), w, h, &img);
    let mut bad: Vec<String> = used
        .iter()
        .filter(|(rgb, a)| *a > 0.0 && (*a < 1.0 || !own.contains(rgb) && !also.contains(rgb)))
        .map(|(rgb, a)| format!("{rgb:06X}@{a}"))
        .collect();
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{name}: not Windows' colours: {bad:?}");
}

/// One review render's conditions: the look, the theme, high contrast and the scale.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct Shot {
    pub look: crate::look::Look,
    pub dark: bool,
    pub high_contrast: bool,
    pub s: f32,
}

/// A stand-in for the wallpaper under a translucent window.
#[cfg(test)]
const WALLPAPER: u32 = 0x5B6B82;

/// Renders one surface the way its window starts a frame (`fluent::begin_frame`), then runs `paint`. A
/// translucent surface is laid over a simulated backdrop afterwards, so the picture shows what the
/// material would look like on a wallpaper. Premultiplied BGRA, every pixel opaque. Nothing here reads the
/// screen or a window.
#[cfg(test)]
pub(crate) fn render_surface(
    kind: crate::look::SurfaceKind,
    shot: Shot,
    w: u32,
    h: u32,
    paint: impl FnOnce(&mut fluent::Canvas, fluent::RectF),
) -> Vec<u8> {
    let p = fluent::palette_for(shot.look, shot.dark);
    render_in(kind, shot, p, w, h, paint)
}

/// `render_surface` in a palette of the caller's.
#[cfg(test)]
fn render_in(
    kind: crate::look::SurfaceKind,
    shot: Shot,
    mut p: fluent::Palette,
    w: u32,
    h: u32,
    paint: impl FnOnce(&mut fluent::Canvas, fluent::RectF),
) -> Vec<u8> {
    let sys = crate::look::SysState {
        dark: shot.dark,
        transparency_on: true,
        high_contrast: shot.high_contrast,
        animations_on: true,
        dwm_backdrop_ok: true,
    };
    if crate::frost::lit(shot.look, shot.high_contrast) {
        p.frost = Some(shot.dark);
    }
    // Offscreen pictures take a fixed light: the live one is a global that other tests change while they draw.
    let light = fluent::light_for(shot.look, sys, crate::frost::Mood::On);
    let material = crate::look::material_for(kind, shot.look, sys);
    let glass = crate::look::surface_glass(kind, shot.look, sys);
    let start = fluent::FrameStart {
        w: w as f32,
        h: h as f32,
        translucent: material != crate::look::Material::Solid && light.is_none(),
        cleartype: crate::look::uses_cleartype(material, false),
        relay_glass: material == crate::look::Material::RelayGlass,
        bg: p.bg,
        glass: &glass,
        light,
        s: shot.s,
        soft: kind != crate::look::SurfaceKind::MainWindow,
    };
    let mut off = Offscreen::new(w, h).expect("offscreen");
    let mut px = off
        .render(|dc| {
            fluent::begin_frame(dc, &start);
            let mut c = fluent::Canvas { dc, s: shot.s, p };
            paint(&mut c, fluent::rectf(0.0, 0.0, w as f32, h as f32));
        })
        .expect("render");
    if start.translucent {
        let (tint, opacity) = crate::snapshot::simulated_backdrop(material, shot.dark);
        let mix = |a: u32, b: u32, t: f32, sh: u32| {
            let (a, b) = (((a >> sh) & 0xFF) as f32, ((b >> sh) & 0xFF) as f32);
            a + (b - a) * t
        };
        // What the material shows through to: the wallpaper pulled toward its tint.
        let under = [
            mix(WALLPAPER, tint, opacity, 0),
            mix(WALLPAPER, tint, opacity, 8),
            mix(WALLPAPER, tint, opacity, 16),
        ];
        for q in px.chunks_mut(4) {
            let k = 1.0 - q[3] as f32 / 255.0;
            for i in 0..3 {
                q[i] = (q[i] as f32 + under[i] * k).round().min(255.0) as u8;
            }
            q[3] = 255;
        }
    }
    px
}

/// Writes `{stem}-{look}-{mode}.png` for both looks and both themes, at each scale in `PB_SNAPSHOT_SCALES`
/// (comma separated, default 1.0; a scale other than 1.0 is added to the name). `size` gives the pixel size
/// at a scale.
#[cfg(test)]
pub(crate) fn write_review(
    kind: crate::look::SurfaceKind,
    stem: &str,
    size: impl Fn(f32) -> (u32, u32),
    paint: impl Fn(&mut fluent::Canvas, fluent::RectF, Shot),
) {
    let dir = eyes_dir();
    let scales: Vec<f32> = std::env::var("PB_SNAPSHOT_SCALES")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .filter(|v: &Vec<f32>| !v.is_empty())
        .unwrap_or_else(|| vec![1.0]);
    for s in scales {
        let (w, h) = size(s);
        for look in [crate::look::Look::Native, crate::look::Look::Relay] {
            for dark in [false, true] {
                let shot = Shot {
                    look,
                    dark,
                    high_contrast: false,
                    s,
                };
                let img = render_surface(kind, shot, w, h, |c, area| paint(c, area, shot));
                let lk = if look == crate::look::Look::Relay {
                    "relay"
                } else {
                    "native"
                };
                let mode = if dark { "dark" } else { "light" };
                let at = if s == 1.0 {
                    String::new()
                } else {
                    format!("-x{s}")
                };
                write_png(&dir.join(format!("{stem}-{lk}-{mode}{at}.png")), w, h, &img);
            }
        }
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::look::{Look, SurfaceKind};

    fn shot(look: Look, dark: bool) -> Shot {
        Shot {
            look,
            dark,
            high_contrast: false,
            s: 1.0,
        }
    }

    #[test]
    fn native_and_relay_differ_on_a_glass_surface() {
        for dark in [false, true] {
            let n = render_surface(
                SurfaceKind::MainWindow,
                shot(Look::Native, dark),
                64,
                48,
                |_, _| {},
            );
            let r = render_surface(
                SurfaceKind::MainWindow,
                shot(Look::Relay, dark),
                64,
                48,
                |_, _| {},
            );
            assert_eq!(n.len(), 64 * 48 * 4);
            assert_ne!(n, r, "dark {dark}");
        }
    }

    #[test]
    fn two_renders_of_one_shot_are_byte_equal() {
        for look in [Look::Native, Look::Relay] {
            let a = render_surface(SurfaceKind::Flyout, shot(look, true), 64, 48, |_, _| {});
            let b = render_surface(SurfaceKind::Flyout, shot(look, true), 64, 48, |_, _| {});
            assert_eq!(a, b);
        }
    }

    /// Native starts as its flat page colour; Relay starts as its light (REDESIGN-COMBINED), except in high
    /// contrast, where the system's colours are all there is.
    #[test]
    fn a_solid_surface_starts_as_the_looks_own_fill() {
        let corner = |look, dark, high_contrast| {
            let shot = Shot {
                high_contrast,
                ..shot(look, dark)
            };
            let px = render_surface(SurfaceKind::Dialog, shot, 8, 8, |_, _| {});
            [px[2], px[1], px[0], px[3]]
        };
        let flat = |look, dark| {
            let bg = fluent::palette_for(look, dark).bg;
            [(bg >> 16) as u8, (bg >> 8) as u8, bg as u8, 255]
        };
        for dark in [false, true] {
            assert_eq!(corner(Look::Native, dark, false), flat(Look::Native, dark));
            assert_eq!(corner(Look::Relay, dark, true), flat(Look::Relay, dark));
            assert_ne!(corner(Look::Relay, dark, false), flat(Look::Relay, dark));
        }
    }
}

#[cfg(test)]
mod offscreen_tests {
    use super::*;

    #[test]
    fn an_offscreen_target_reads_back_what_was_drawn() {
        let mut off = Offscreen::new(8, 8).expect("offscreen");
        let px = off
            .render(|dc| {
                // SAFETY: drawing calls inside the render's BeginDraw/EndDraw.
                unsafe {
                    dc.Clear(Some(&color(0xFFFFFF, 1.0)));
                    if let Ok(b) = dc.CreateSolidColorBrush(&color(0x3651C5, 1.0), None) {
                        let r = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                            left: 2.0,
                            top: 2.0,
                            right: 6.0,
                            bottom: 6.0,
                        };
                        dc.FillRectangle(&r, &b);
                    }
                }
            })
            .expect("render");
        assert_eq!(px.len(), 8 * 8 * 4);
        let at = |x: usize, y: usize| &px[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
        assert_eq!(at(3, 3), [0xC5, 0x51, 0x36, 0xFF], "BGRA of the fill");
        assert_eq!(at(0, 0), [0xFF, 0xFF, 0xFF, 0xFF], "the clear colour");
    }

    #[test]
    fn offscreen_rendering_makes_no_window() {
        use windows::core::BOOL;
        use windows::Win32::{
            Foundation::LPARAM, System::Threading::GetCurrentThreadId,
            UI::WindowsAndMessaging::EnumThreadWindows,
        };
        unsafe extern "system" fn count(_h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: `l` points at the counter below for the length of the call.
            unsafe { *(l.0 as *mut u32) += 1 };
            BOOL(1)
        }
        let windows_now = || {
            let mut n = 0u32;
            // SAFETY: enumerates this thread's windows into a counter that outlives the call.
            unsafe {
                let _ = EnumThreadWindows(
                    GetCurrentThreadId(),
                    Some(count),
                    LPARAM(&mut n as *mut u32 as isize),
                );
            }
            n
        };
        let before = windows_now();
        let mut off = Offscreen::new(16, 16).expect("offscreen");
        off.render(|_| {}).expect("render");
        assert_eq!(windows_now(), before);
    }
}
