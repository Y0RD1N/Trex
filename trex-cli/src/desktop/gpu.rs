//! One D3D11 device per active monitor, owned by one worker. The staging texture
//! is a single-slot mailbox. CPU readback only happens for an explicit request.
use super::{windows as desktop, *};
use ::windows::{
    core::{factory, Interface},
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN},
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
};
use image::RgbaImage;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

#[derive(Clone, Copy, PartialEq)]
struct Area {
    monitor: u32,
    screen: (u32, u32),
    rect: [u32; 4],
}
type Reply = Sender<(RgbaImage, &'static str)>;
struct Worker {
    area: Area,
    requests: Sender<Reply>,
}
#[derive(Clone, Default)]
pub(super) struct Feed(Arc<Mutex<Option<Worker>>>);
impl Feed {
    pub fn stop(&self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }
    pub fn read(
        &self,
        monitor: &xcap::Monitor,
        rect: [u32; 4],
    ) -> Result<(RgbaImage, &'static str)> {
        let area = Area {
            monitor: monitor.id()?,
            screen: (monitor.width()?, monitor.height()?),
            rect,
        };
        let mut slot = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("capture stopped"))?;
        for _ in 0..2 {
            if slot.as_ref().is_none_or(|w| w.area != area) {
                *slot = None;
                let (requests, rx) = mpsc::channel();
                std::thread::Builder::new()
                    .name("trex-d3d11".into())
                    .spawn(move || {
                        let _ = pump(area, rx);
                    })?;
                *slot = Some(Worker { area, requests });
            }
            let (tx, rx) = mpsc::channel();
            if slot.as_ref().unwrap().requests.send(tx).is_err() {
                *slot = None;
                continue;
            }
            if let Ok(frame) = rx.recv_timeout(Duration::from_millis(220)) {
                return Ok(frame);
            }
            *slot = None;
            break;
        }
        bail!("GPU capture unavailable")
    }
}

enum Source {
    Dxgi(IDXGIOutputDuplication),
    Wgc(Direct3D11CaptureFramePool, GraphicsCaptureSession),
}
struct Device {
    source: Source,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<ID3D11Texture2D>,
    area: Area,
}
impl Drop for Device {
    fn drop(&mut self) {
        if let Source::Wgc(pool, session) = &self.source {
            let _ = session.Close();
            let _ = pool.Close();
        }
    }
}
fn device(adapter: Option<&IDXGIAdapter>) -> Result<ID3D11Device> {
    let mut out = None;
    let driver = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    unsafe {
        D3D11CreateDevice(
            adapter,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut out),
            None,
            None,
        )?;
    }
    out.context("missing D3D11 device")
}
impl Device {
    fn dxgi(area: Area) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            for i in 0..16 {
                let Ok(adapter) = factory.EnumAdapters1(i) else {
                    break;
                };
                for j in 0..32 {
                    let Ok(output) = adapter.EnumOutputs(j) else {
                        break;
                    };
                    let desc = output.GetDesc()?;
                    if desc.Monitor.0 as u32 != area.monitor {
                        continue;
                    }
                    ensure!(
                        desc.Rotation == DXGI_MODE_ROTATION_IDENTITY,
                        "rotated monitor"
                    );
                    let device = device(Some(&adapter.cast()?))?;
                    let context = device.GetImmediateContext()?;
                    let dupe = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
                    return Ok(Self {
                        source: Source::Dxgi(dupe),
                        device,
                        context,
                        staging: None,
                        area,
                    });
                }
            }
        }
        bail!("no DXGI output")
    }
    fn wgc(area: Area) -> Result<Self> {
        ensure!(GraphicsCaptureSession::IsSupported()?, "WGC unavailable");
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(HMONITOR(area.monitor as usize as _))? };
        let size = item.Size()?;
        ensure!(
            (size.Width as u32, size.Height as u32) == area.screen,
            "monitor changed"
        );
        let device = device(None)?;
        let context = unsafe { device.GetImmediateContext()? };
        let dxgi: IDXGIDevice = device.cast()?;
        let surface: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &surface,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture()?;
        Ok(Self {
            source: Source::Wgc(pool, session),
            device,
            context,
            staging: None,
            area,
        })
    }
    fn copy(&mut self, texture: ID3D11Texture2D) -> Result<()> {
        let [x, y, w, h] = self.area.rect;
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            ensure!(
                desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                    && (desc.Width, desc.Height) == self.area.screen
                    && x.checked_add(w).is_some_and(|n| n <= desc.Width)
                    && y.checked_add(h).is_some_and(|n| n <= desc.Height),
                "unexpected monitor texture"
            );
            if self.staging.is_none() {
                desc.Width = w;
                desc.Height = h;
                desc.BindFlags = 0;
                desc.MiscFlags = 0;
                desc.Usage = D3D11_USAGE_STAGING;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut self.staging))?;
            }
            let bounds = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + w,
                bottom: y + h,
                back: 1,
            };
            self.context.CopySubresourceRegion(
                self.staging.as_ref().context("no staging texture")?,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&bounds),
            );
        }
        Ok(())
    }
    fn update(&mut self) -> Result<()> {
        match &self.source {
            Source::Dxgi(output) => unsafe {
                let output = output.clone();
                let mut resource = None;
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                if let Err(e) = output.AcquireNextFrame(
                    if self.staging.is_some() { 0 } else { 12 },
                    &mut info,
                    &mut resource,
                ) {
                    if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                        return Ok(());
                    }
                    return Err(e.into());
                }
                let copied = (|| {
                    if info.LastPresentTime != 0 {
                        self.copy(resource.context("no DXGI frame")?.cast()?)?;
                    }
                    Ok::<_, anyhow::Error>(())
                })();
                output.ReleaseFrame()?;
                copied
            },
            Source::Wgc(pool, _) => {
                let Ok(frame) = pool.TryGetNextFrame() else {
                    return Ok(());
                };
                let result = (|| {
                    let size = frame.ContentSize()?;
                    ensure!(
                        (size.Width as u32, size.Height as u32) == self.area.screen,
                        "screen changed"
                    );
                    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                    self.copy(unsafe { access.GetInterface()? })
                })();
                let _ = frame.Close();
                result
            }
        }
    }
    fn pixels(&self) -> Result<RgbaImage> {
        let [_, _, w, h] = self.area.rect;
        let staging = self.staging.as_ref().context("no monitor frame")?;
        let stride = w as usize * 4;
        let mut data = vec![0u8; stride * h as usize];
        unsafe {
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let pitch = map.RowPitch as usize;
            let valid = !map.pData.is_null() && pitch >= stride;
            if valid {
                for (i, row) in data.chunks_exact_mut(stride).enumerate() {
                    // Map returned a BGRA texture of h rows, with RowPitch bytes per row.
                    std::ptr::copy_nonoverlapping(
                        map.pData.cast::<u8>().add(i * pitch),
                        row.as_mut_ptr(),
                        stride,
                    );
                }
            }
            self.context.Unmap(staging, 0);
            ensure!(valid, "invalid mapped texture");
        }
        for pixel in data.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        ensure!(
            data.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]),
            "empty GPU frame"
        );
        RgbaImage::from_raw(w, h, data).context("invalid texture dimensions")
    }
}

fn pump(area: Area, rx: Receiver<Reply>) -> Result<()> {
    let _dpi = desktop::DpiScope::enter()?;
    let mut pending = Some(rx.recv()?);
    desktop::ensure_interactive()?;
    let mut device = Device::dxgi(area).or_else(|_| Device::wgc(area))?;
    let mut active = Instant::now();
    while active.elapsed() < Duration::from_secs(3) {
        let start = Instant::now();
        if pending.is_none() {
            match rx.try_recv() {
                Ok(tx) => pending = Some(tx),
                Err(TryRecvError::Empty) => (),
                Err(TryRecvError::Disconnected) => break,
            }
        }
        desktop::ensure_interactive()?;
        device.update()?;
        if device.staging.is_some() {
            if let Some(tx) = pending.take() {
                let backend = match device.source {
                    Source::Dxgi(_) => "dxgi",
                    Source::Wgc(..) => "wgc",
                };
                if tx.send((device.pixels()?, backend)).is_err() {
                    break;
                }
                active = Instant::now();
            }
        }
        if let Some(rest) = Duration::from_millis(16).checked_sub(start.elapsed()) {
            if pending.is_some() {
                std::thread::sleep(rest);
            } else {
                match rx.recv_timeout(rest) {
                    Ok(tx) => pending = Some(tx),
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "reads a small region on the primary display into memory"]
fn gpu_probe() -> Result<()> {
    let _dpi = desktop::DpiScope::enter()?;
    let monitor = xcap::Monitor::all()?
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .context("no display")?;
    let feed = Feed::default();
    for i in 0..5 {
        let start = Instant::now();
        let (pixels, backend) = feed.read(&monitor, [12, 14, 320, 180])?;
        ensure!(pixels.dimensions() == (320, 180));
        println!("frame {i} {backend}: {:?}", start.elapsed());
    }
    feed.stop();
    Ok(())
}
