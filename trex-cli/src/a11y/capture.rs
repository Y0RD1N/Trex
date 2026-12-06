//! Single-window capture. The compositor targets an HWND directly.
use anyhow::{ensure, Context, Result};
use image::RgbaImage;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::{factory, Interface};
use windows::Graphics::{
    Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
    DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
};
use windows::Win32::{
    Foundation::{HMODULE, HWND},
    Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::IDXGIDevice},
    System::WinRT::{
        Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
        Graphics::Capture::IGraphicsCaptureItemInterop,
    },
};

pub(super) fn window_image(
    hwnd: HWND,
    expected: (u32, u32),
    cancel: &AtomicBool,
) -> Result<RgbaImage> {
    ensure!(
        GraphicsCaptureSession::IsSupported()?,
        "Windows Graphics Capture is unavailable"
    );
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd)? };
    let size = item.Size()?;
    ensure!(
        (size.Width as u32, size.Height as u32) == expected && size.Width > 0 && size.Height > 0,
        "the window's capture bounds do not match its screen bounds"
    );
    ensure!(
        u64::from(expected.0) * u64::from(expected.1) <= 16_000_000,
        "window is too large to capture"
    );
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device = device.context("no Direct3D device")?;
    let dxgi: IDXGIDevice = device.cast()?;
    let surface_device: IDirect3DDevice =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &surface_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )?;
    let result = (|| {
        let session = pool.CreateCaptureSession(&item)?;
        let result = (|| {
            // Older Windows builds may not support this setting.
            let _ = session.SetIsCursorCaptureEnabled(false);
            session.StartCapture()?;
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                ensure!(!cancel.load(Ordering::Relaxed), "capture cancelled");
                if let Ok(frame) = pool.TryGetNextFrame() {
                    let result = (|| {
                        ensure!(
                            frame.ContentSize()? == size,
                            "window changed size during capture"
                        );
                        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
                        read_texture(&device, &texture, expected)
                    })();
                    let _ = frame.Close();
                    return result;
                }
                ensure!(Instant::now() < deadline, "Windows did not deliver a frame");
                std::thread::sleep(Duration::from_millis(15));
            }
        })();
        let _ = session.Close();
        result
    })();
    let _ = pool.Close();
    result
}

fn read_texture(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    size: (u32, u32),
) -> Result<RgbaImage> {
    let (width, height) = size;
    let mut bytes = vec![0u8; width as usize * height as usize * 4];
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        ensure!(
            (desc.Width, desc.Height) == size,
            "unexpected capture texture size"
        );
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging: ID3D11Resource = staging.context("no staging texture")?.cast()?;
        let source: ID3D11Resource = texture.cast()?;
        let context = device.GetImmediateContext()?;
        context.CopyResource(&staging, &source);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let row_bytes = width as usize * 4;
        if mapped.pData.is_null() || (mapped.RowPitch as usize) < row_bytes {
            context.Unmap(&staging, 0);
            anyhow::bail!("invalid capture texture layout");
        }
        for (row, out) in bytes.chunks_exact_mut(row_bytes).enumerate() {
            let start = mapped
                .pData
                .cast::<u8>()
                .add(row * mapped.RowPitch as usize);
            out.copy_from_slice(std::slice::from_raw_parts(start, row_bytes));
        }
        context.Unmap(&staging, 0);
    }
    ensure!(
        bytes
            .chunks_exact(4)
            .any(|pixel| pixel[3] != 0 && pixel[..3] != [0, 0, 0]),
        "window returned an empty or black frame"
    );
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        if pixel[3] == 0 {
            pixel.copy_from_slice(&[0, 0, 0, 255]);
        }
    }
    RgbaImage::from_raw(width, height, bytes).context("invalid image dimensions")
}
