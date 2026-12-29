use crate::geometry::{Pixels, Region};
use anyhow::{Context, Result, bail, ensure};
use pulse_ui::egui::{Color32, ColorImage};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice,
            },
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        },
    },
    core::{Interface, factory},
};

pub const PERIOD: Duration = Duration::from_millis(100);
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub struct Apartment;

impl Apartment {
    pub fn enter() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub struct Device {
    native: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
}

impl Device {
    pub fn new() -> Result<Self> {
        let (mut device, mut context) = (None, None);
        let mut create = |driver| unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
        let native = device.context("No D3D11 device")?;
        let dxgi: IDXGIDevice = native.cast()?;
        let winrt = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        Ok(Self {
            native,
            context: context.context("No D3D11 context")?,
            winrt,
        })
    }
}

#[derive(Clone)]
pub struct Image {
    pub window: [usize; 2],
    pub area: Pixels,
    pub pixels: Arc<ColorImage>,
}

#[derive(Default)]
struct Readback {
    staging: Option<([usize; 2], ID3D11Texture2D)>,
}

fn descriptor([w, h]: [usize; 2]) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}

impl Readback {
    fn copy(
        &mut self,
        gpu: &Device,
        texture: &ID3D11Texture2D,
        window: [usize; 2],
        crop: Region,
    ) -> Result<Image> {
        let area = crop
            .pixels(window, true)
            .context("Invalid capture region")?;
        let mut src = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut src) };
        ensure!(
            src.Width as usize >= window[0]
                && src.Height as usize >= window[1]
                && src.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                && src.SampleDesc.Count == 1,
            "Unexpected capture surface"
        );

        let size = [area.w, area.h];
        if self.staging.as_ref().is_none_or(|s| s.0 != size) {
            let desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..descriptor(size)
            };
            let mut output = None;
            unsafe { gpu.native.CreateTexture2D(&desc, None, Some(&mut output))? };
            self.staging = Some((size, output.context("Cannot allocate capture buffer")?));
        }
        let staging = &self.staging.as_ref().unwrap().1;
        let region = D3D11_BOX {
            left: area.x as u32,
            top: area.y as u32,
            front: 0,
            right: (area.x + area.w) as u32,
            bottom: (area.y + area.h) as u32,
            back: 1,
        };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let mut pixels = Vec::with_capacity(area.w * area.h);
        unsafe {
            gpu.context
                .CopySubresourceRegion(staging, 0, 0, 0, 0, texture, 0, Some(&region));
            gpu.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            if map.pData.is_null() || (map.RowPitch as usize) < area.w * 4 {
                gpu.context.Unmap(staging, 0);
                bail!("Invalid D3D11 row stride");
            }
            // RowPitch includes driver padding. Read only initialized pixels, before Unmap.
            for y in 0..area.h {
                let row = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                let bytes = std::slice::from_raw_parts(row, area.w * 4);
                pixels.extend(bytes.as_chunks::<4>().0.iter().map(|p| {
                    if p[3] == 0 {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(p[2], p[1], p[0])
                    }
                }));
            }
            gpu.context.Unmap(staging, 0);
        }
        Ok(Image {
            window,
            area,
            pixels: Arc::new(ColorImage::new(size, pixels)),
        })
    }
}

pub struct Stream {
    item: GraphicsCaptureItem,
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    token: i64,
    ended: Arc<AtomicBool>,
    readback: Readback,
    pub size: [usize; 2],
}

fn dimensions(size: SizeInt32, budget: usize) -> Result<[usize; 2]> {
    let (w, h) = (size.Width, size.Height);
    ensure!(
        (1..=8192).contains(&w) && (1..=8192).contains(&h),
        "Resize this window (maximum side: 8192 px)"
    );
    ensure!(
        w as usize * h as usize <= budget,
        "Capture budget exceeded. Reduce window sizes."
    );
    Ok([w as usize, h as usize])
}

pub enum Poll {
    Idle,
    Resizing,
    Fresh(Image),
}

impl Stream {
    pub fn open(gpu: &Device, hwnd: isize, budget: usize) -> Result<Self> {
        ensure!(
            GraphicsCaptureSession::IsSupported()?,
            "Windows Graphics Capture is unavailable"
        );
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(HWND(hwnd as _))? };
        let size = item.Size()?;
        let dims = dimensions(size, budget)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&gpu.winrt, FORMAT, 2, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        // Newer versions of Windows can also throttle the producer itself.
        let _ = session.SetMinUpdateInterval(TimeSpan {
            Duration: (PERIOD.as_nanos() / 100) as i64,
        });
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIncludeSecondaryWindows(false);
        let ended = Arc::new(AtomicBool::new(false));
        let closed = ended.clone();
        let token = item.Closed(&TypedEventHandler::new(move |_, _| {
            closed.store(true, Ordering::Release);
            Ok(())
        }))?;
        let stream = Self {
            item,
            session,
            pool,
            token,
            ended,
            readback: Readback::default(),
            size: dims,
        };
        stream.session.StartCapture()?;
        Ok(stream)
    }

    pub fn closed(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub fn poll(&mut self, gpu: &Device, crop: Region, budget: usize) -> Result<Poll> {
        dimensions(
            SizeInt32 {
                Width: self.size[0] as i32,
                Height: self.size[1] as i32,
            },
            budget,
        )?;
        let mut latest = None;
        // A null WinRT success is an empty pool. Drain at most its two buffers.
        for _ in 0..2 {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => {
                    if let Some(old) = latest.replace(frame) {
                        old.Close()?;
                    }
                }
                Err(e) if e.code().is_ok() => break,
                Err(e) => return Err(e.into()),
            }
        }
        let Some(frame) = latest else {
            return Ok(Poll::Idle);
        };
        let size = frame.ContentSize()?;
        let dims = dimensions(size, budget)?;
        if dims != self.size {
            frame.Close()?;
            self.pool.Recreate(&gpu.winrt, FORMAT, 2, size)?;
            self.size = dims;
            self.readback = Readback::default();
            return Ok(Poll::Resizing);
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let image = self.readback.copy(gpu, &texture, dims, crop);
        drop(texture);
        drop(access);
        frame.Close()?;
        image.map(Poll::Fresh)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_d3d_readback_of_synthetic_texture_respects_box_stride_and_color() -> Result<()> {
        let _apartment = Apartment::enter()?;
        let device = Device::new()?;
        let mut texture = None;
        let data = (0..24u8)
            .map(|i| [i, 23 - i, 100 + i, 255])
            .collect::<Vec<_>>();
        let initial = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: 6 * 4,
            ..Default::default()
        };
        unsafe {
            device.native.CreateTexture2D(
                &descriptor([6, 4]),
                Some(&initial),
                Some(&mut texture),
            )?
        };
        let crop = Region {
            left: 0.5,
            top: 0.25,
            right: 1.,
            bottom: 0.75,
        };
        let frame = Readback::default().copy(&device, &texture.unwrap(), [6, 4], crop)?;
        assert_eq!(frame.pixels.size, [3, 2]);
        assert_eq!(frame.pixels.pixels[0], Color32::from_rgb(109, 14, 9));
        assert_eq!(frame.pixels.pixels[5], Color32::from_rgb(117, 6, 17));
        Ok(())
    }
}
