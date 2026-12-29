//! DXGI Desktop Duplication capture backend for Windows with HDR/format guard,
//! pointer-only update tracking, cursor compositing, and clean GDI fallback.
use crate::{composite_cursor_on_bgra, current_cursor_sig, set_opaque_alpha, GdiSurface};
use novadesk_media::RawFrame;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_MODE_ROTATION_IDENTITY, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

pub(crate) enum DxgiOutcome {
    Frame(RawFrame),
    Unchanged,
    NeedInitialFrame,
    Fallback,
}

pub(crate) struct DxgiOutputCapture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dupl: IDXGIOutputDuplication,
    staging: Option<ID3D11Texture2D>,
    staging_dims: (u32, u32),
    staging_format: DXGI_FORMAT,
    target_rect: (i32, i32, u32, u32),
    has_captured: bool,
    clean_buf: Vec<u8>,
    clean_dims: (u32, u32),
    recycled_buf: Option<Vec<u8>>,
    last_cursor: Option<(i32, i32, isize)>,
    cursor_scratch: Option<GdiSurface>,
}

// Safety: Owned exclusively by `WindowsScreenCapture` on a single dedicated capture thread.
unsafe impl Send for DxgiOutputCapture {}

impl DxgiOutputCapture {
    /// Initializes DXGI Desktop Duplication for an output matching `desired_rect`
    /// `(left, top, width, height)`, returning `None` if no exact output matches
    /// (e.g. virtual desktop spanning multiple monitors, Session 0, or UAC secure desktop).
    pub(crate) fn new(desired_rect: (i32, i32, u32, u32)) -> Option<Self> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
            let mut adapter_idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
                adapter_idx += 1;
                let mut output_idx = 0u32;
                while let Ok(output) = adapter.EnumOutputs(output_idx) {
                    output_idx += 1;
                    let Ok(desc) = output.GetDesc() else {
                        continue;
                    };
                    if !desc.AttachedToDesktop.as_bool()
                        || desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                    {
                        continue;
                    }
                    let r = desc.DesktopCoordinates;
                    let w = (r.right - r.left).max(0) as u32;
                    let h = (r.bottom - r.top).max(0) as u32;
                    if (r.left, r.top, w, h) != desired_rect {
                        continue;
                    }
                    let Ok(output1) = output.cast::<IDXGIOutput1>() else {
                        continue;
                    };
                    let mut device: Option<ID3D11Device> = None;
                    let mut context: Option<ID3D11DeviceContext> = None;
                    let hr = D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        Default::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    );
                    if hr.is_err() {
                        continue;
                    }
                    let (Some(device), Some(context)) = (device, context) else {
                        continue;
                    };
                    let Ok(dupl) = output1.DuplicateOutput(&device) else {
                        continue;
                    };
                    return Some(Self {
                        device,
                        context,
                        dupl,
                        staging: None,
                        staging_dims: (0, 0),
                        staging_format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        target_rect: desired_rect,
                        has_captured: false,
                        clean_buf: Vec::new(),
                        clean_dims: (0, 0),
                        recycled_buf: None,
                        last_cursor: None,
                        cursor_scratch: None,
                    });
                }
            }
            None
        }
    }

    pub(crate) fn target_rect(&self) -> (i32, i32, u32, u32) {
        self.target_rect
    }

    pub(crate) fn recycle_buffer(&mut self, buf: Vec<u8>) {
        self.recycled_buf = Some(buf);
    }

    fn take_output_buf(&mut self, expected: usize) -> Vec<u8> {
        if let Some(mut buf) = self.recycled_buf.take() {
            if buf.len() == expected {
                return buf;
            }
            if buf.capacity() >= expected {
                buf.resize(expected, 0);
                return buf;
            }
        }
        vec![0u8; expected]
    }

    fn emit_cached_with_cursor(&mut self, force: bool) -> DxgiOutcome {
        let (width, height) = self.clean_dims;
        if width == 0 || height == 0 || self.clean_buf.is_empty() {
            return if force {
                DxgiOutcome::NeedInitialFrame
            } else {
                DxgiOutcome::Unchanged
            };
        }
        let cur_sig = current_cursor_sig(self.target_rect.0, self.target_rect.1, width, height);
        if !force && cur_sig == self.last_cursor {
            return DxgiOutcome::Unchanged;
        }
        let mut data = self.take_output_buf(self.clean_buf.len());
        data.copy_from_slice(&self.clean_buf);
        self.last_cursor = composite_cursor_on_bgra(
            &mut data,
            width,
            height,
            self.target_rect.0,
            self.target_rect.1,
            &mut self.cursor_scratch,
        );
        DxgiOutcome::Frame(RawFrame {
            width,
            height,
            pts_ms: now_ms(),
            data,
        })
    }

    pub(crate) fn capture(&mut self, force: bool) -> DxgiOutcome {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            let timeout_ms = if self.has_captured { 0 } else { 50 };
            let res = self
                .dupl
                .AcquireNextFrame(timeout_ms, &mut info, &mut resource);
            if let Err(err) = res {
                if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                    if !self.has_captured {
                        return if force {
                            DxgiOutcome::NeedInitialFrame
                        } else {
                            DxgiOutcome::Unchanged
                        };
                    }
                    return self.emit_cached_with_cursor(force);
                }
                if err.code() == DXGI_ERROR_ACCESS_LOST {
                    return DxgiOutcome::Fallback;
                }
                return DxgiOutcome::Fallback;
            }

            // On pointer-only updates (`LastPresentTime == 0 && AccumulatedFrames == 0`),
            // DXGI does not guarantee a populated desktop texture before the first present.
            let desktop_updated = info.LastPresentTime != 0 || info.AccumulatedFrames > 0;
            if !desktop_updated {
                let _ = self.dupl.ReleaseFrame();
                if !self.has_captured {
                    return if force {
                        DxgiOutcome::NeedInitialFrame
                    } else {
                        DxgiOutcome::Unchanged
                    };
                }
                return self.emit_cached_with_cursor(force);
            }

            let outcome = (|| -> Option<(u32, u32)> {
                let res = resource?;
                let tex: ID3D11Texture2D = res.cast().ok()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let width = desc.Width;
                let height = desc.Height;
                // Only 8-bit BGRA can be copied directly into our staging surface; HDR/10-bit
                // surfaces must fall back to GDI so DWM tone-maps cleanly instead of black.
                if width == 0
                    || height == 0
                    || (desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                        && desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB)
                {
                    return None;
                }
                if self.staging.is_none()
                    || self.staging_dims != (width, height)
                    || self.staging_format != desc.Format
                {
                    let staging_desc = D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: desc.Format,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut stg: Option<ID3D11Texture2D> = None;
                    self.device
                        .CreateTexture2D(&staging_desc, None, Some(&mut stg))
                        .ok()?;
                    self.staging = stg;
                    self.staging_dims = (width, height);
                    self.staging_format = desc.Format;
                }
                let staging = self.staging.as_ref()?;
                self.context.CopyResource(staging, &tex);

                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .ok()?;
                let row_bytes = (width as usize) * 4;
                let total_bytes = row_bytes * (height as usize);
                let pitch = mapped.RowPitch as usize;
                if self.clean_buf.len() != total_bytes {
                    self.clean_buf.resize(total_bytes, 0);
                }
                let src_base = mapped.pData.cast::<u8>();
                if pitch == row_bytes {
                    let src_all = std::slice::from_raw_parts(src_base, total_bytes);
                    self.clean_buf.copy_from_slice(src_all);
                } else {
                    for y in 0..(height as usize) {
                        let src_row =
                            std::slice::from_raw_parts(src_base.add(y * pitch), row_bytes);
                        self.clean_buf[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src_row);
                    }
                }
                self.context.Unmap(staging, 0);
                set_opaque_alpha(&mut self.clean_buf);
                self.clean_dims = (width, height);

                Some((width, height))
            })();

            let _ = self.dupl.ReleaseFrame();
            match outcome {
                Some((width, height)) => {
                    self.has_captured = true;
                    let mut data = self.take_output_buf(self.clean_buf.len());
                    data.copy_from_slice(&self.clean_buf);
                    self.last_cursor = composite_cursor_on_bgra(
                        &mut data,
                        width,
                        height,
                        self.target_rect.0,
                        self.target_rect.1,
                        &mut self.cursor_scratch,
                    );
                    DxgiOutcome::Frame(RawFrame {
                        width,
                        height,
                        pts_ms: now_ms(),
                        data,
                    })
                }
                None => DxgiOutcome::Fallback,
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
