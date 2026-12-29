use novadesk_domain::{DisplayTopology, RemoteInputEvent, SessionScope};
#[cfg(not(target_os = "android"))]
use novadesk_host::HostInputInjector;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use novadesk_media::{
    codec::{EncodedJpeg, FrameSource, JpegEncodeScratch, JpegVideoPacket},
    RawFrame,
};
#[cfg(target_os = "linux")]
use novadesk_platform_linux::{
    probe::LinuxHostProbe,
    wayland_live::{WaylandInputHandle, WaylandLiveSession},
    x11_live::{X11LiveCapture, X11LiveInjector},
    DisplayServer,
};
#[cfg(target_os = "windows")]
use novadesk_platform_windows::{
    enumerate_topology as win_topology, WindowsInputInjector, WindowsScreenCapture,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(not(target_os = "android"))]
use std::time::{Duration, Instant};

pub(crate) struct EncodedPacket {
    pub bytes: Vec<u8>,
    pub is_h264_delta: bool,
    pub is_tile_diff: bool,
}

pub enum LiveHostRuntime {
    #[cfg(target_os = "windows")]
    Windows {
        capture: WindowsScreenCapture,
        injector: WindowsInputInjector,
        topology: DisplayTopology,
    },
    #[cfg(target_os = "linux")]
    LinuxX11 {
        capture: Box<X11LiveCapture>,
        injector: Box<X11LiveInjector>,
        topology: DisplayTopology,
    },
    #[cfg(target_os = "linux")]
    LinuxWayland { session: WaylandLiveSession },
    #[cfg(target_os = "android")]
    Unsupported,
}

// Sparse sampling can miss a caret or a single color-channel change until
// the periodic refresh. Retain ownership of the last frame without copying it.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[derive(Default)]
struct FrameCache {
    last: Option<(Arc<RawFrame>, crate::stream::Profile, bool, Instant)>,
    encoder: crate::hardware::HardwareEncoder,
    jpeg_scratch: JpegEncodeScratch,
    last_was_h264: bool,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl FrameCache {
    fn refresh_interval(profile: crate::stream::Profile) -> Duration {
        // Extended streams have 500ms NDQ/NDP keepalives and exact pixel/damage checks,
        // while keeping a 2s safety refresh net against any compositor/capture edge cases.
        if profile.extended {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(1)
        }
    }

    /// Returns `true` when geometry, codec, crop, or effective output width changed.
    fn is_structural_change(
        frame_width: u32,
        old: crate::stream::Profile,
        old_cropped: bool,
        next: crate::stream::Profile,
        next_cropped: bool,
    ) -> bool {
        let eff_old_w = if old.width == 0 {
            frame_width
        } else {
            frame_width.min(old.width)
        };
        let eff_next_w = if next.width == 0 {
            frame_width
        } else {
            frame_width.min(next.width)
        };
        old.monitor_id != next.monitor_id
            || old_cropped != next_cropped
            || old.h264 != next.h264
            || old.pframe != next.pframe
            || old.extended != next.extended
            || eff_old_w != eff_next_w
    }

    fn needs_refresh(&self, profile: crate::stream::Profile, host_cropped: bool) -> bool {
        let Some((prev, old, old_cropped, sent)) = &self.last else {
            return true;
        };
        Self::is_structural_change(prev.width, *old, *old_cropped, profile, host_cropped)
            || profile.quality > old.quality
            || sent.elapsed() >= Self::refresh_interval(profile)
    }

    fn store_last(
        &mut self,
        frame: Arc<RawFrame>,
        profile: crate::stream::Profile,
        host_cropped: bool,
    ) -> Option<Vec<u8>> {
        let prev = self
            .last
            .replace((frame, profile, host_cropped, Instant::now()));
        prev.and_then(|(old_arc, _, _, _)| Arc::try_unwrap(old_arc).ok().map(|f| f.data))
    }

    #[cfg(test)]
    fn encode(
        &mut self,
        frame: RawFrame,
        profile: crate::stream::Profile,
        start: Instant,
    ) -> Result<Option<Vec<u8>>, String> {
        self.encode_ext(frame, profile, start, false, false, false)
            .map(|(opt, _)| opt.map(|p| p.bytes))
    }

    #[cfg(any(target_os = "linux", target_os = "windows", test))]
    fn reencode_last(
        &mut self,
        profile: crate::stream::Profile,
        start: Instant,
        host_cropped: bool,
        force_keyframe: bool,
    ) -> Result<(Option<EncodedPacket>, Option<Vec<u8>>), String> {
        let Some((prev, old_profile, old_cropped, _)) = &self.last else {
            return Ok((None, None));
        };
        // Never re-emit a stale frame captured for a different monitor or crop state.
        if old_profile.monitor_id != profile.monitor_id || *old_cropped != host_cropped {
            return Ok((None, None));
        }
        let frame = Arc::clone(prev);
        self.encode_arc(frame, profile, start, host_cropped, force_keyframe, true)
    }

    fn encode_ext(
        &mut self,
        frame: RawFrame,
        profile: crate::stream::Profile,
        start: Instant,
        host_cropped: bool,
        force_keyframe: bool,
        skip_pixel_cmp: bool,
    ) -> Result<(Option<EncodedPacket>, Option<Vec<u8>>), String> {
        let (structural_change, quality_upgraded, refresh_due) = match &self.last {
            Some((prev, old, old_cropped, sent)) => (
                Self::is_structural_change(prev.width, *old, *old_cropped, profile, host_cropped),
                profile.quality > old.quality,
                sent.elapsed() >= Self::refresh_interval(profile),
            ),
            None => (true, false, true),
        };

        if !skip_pixel_cmp
            && !force_keyframe
            && !structural_change
            && !quality_upgraded
            && !refresh_due
        {
            if let Some((prev, _, _, _)) = &self.last {
                if prev.width == frame.width
                    && prev.height == frame.height
                    && prev.data == frame.data
                {
                    return Ok((None, Some(frame.data)));
                }
            }
        }
        self.encode_arc(
            Arc::new(frame),
            profile,
            start,
            host_cropped,
            force_keyframe,
            false,
        )
    }

    fn encode_arc(
        &mut self,
        frame: Arc<RawFrame>,
        profile: crate::stream::Profile,
        start: Instant,
        host_cropped: bool,
        force_keyframe: bool,
        bypass_static: bool,
    ) -> Result<(Option<EncodedPacket>, Option<Vec<u8>>), String> {
        let capture = start.elapsed().as_micros() as u32;
        let encode = Instant::now();
        let started = crate::stream::now().saturating_sub(u64::from(capture) / 1000);
        let (structural_change, quality_upgraded, refresh_due) = match &self.last {
            Some((prev, old, old_cropped, sent)) => (
                Self::is_structural_change(prev.width, *old, *old_cropped, profile, host_cropped),
                profile.quality > old.quality,
                bypass_static || sent.elapsed() >= Self::refresh_interval(profile),
            ),
            None => (true, false, true),
        };

        let hw = if profile.h264 {
            self.encoder.encode_ext(
                &frame,
                profile.width,
                profile.quality,
                profile.fps,
                profile.pframe,
                force_keyframe || structural_change || !self.last_was_h264,
            )
        } else {
            self.encoder.reset();
            None
        };

        if let Some(h264) = hw {
            self.last_was_h264 = true;
            self.jpeg_scratch.reset();
            let codec = if h264.keyframe {
                crate::stream::CODEC_H264_KEY
            } else {
                crate::stream::CODEC_H264_DELTA
            };
            let bytes = if profile.extended {
                crate::stream::packet_ext(
                    profile,
                    codec,
                    host_cropped,
                    (frame.width, frame.height),
                    started,
                    capture,
                    encode.elapsed().as_micros() as u32,
                    &h264.bytes,
                )
            } else {
                h264.bytes
            };
            let recycled = self.store_last(frame, profile, host_cropped);
            return Ok((
                Some(EncodedPacket {
                    bytes,
                    is_h264_delta: !h264.keyframe,
                    is_tile_diff: false,
                }),
                recycled,
            ));
        }

        let switched_from_h264 = self.last_was_h264;
        self.last_was_h264 = false;

        if profile.extended {
            // Congestion-driven quality/fps downgrades (with identical geometry) deliberately
            // keep `force_full = false` so `JpegEncodeScratch` can emit small tile-diffs or
            // skip static screens instead of spiking bandwidth with a full JPEG.
            let force_full = force_keyframe
                || structural_change
                || quality_upgraded
                || refresh_due
                || switched_from_h264;
            let encoded = self
                .jpeg_scratch
                .encode_incremental_with_prefix(
                    &frame,
                    profile.width,
                    profile.quality,
                    profile.tile_diff,
                    force_full,
                    crate::stream::NDS1_HEADER_LEN,
                )
                .map_err(|e| e.to_string())?;
            let (codec, is_tile_diff, mut bytes) = match encoded {
                EncodedJpeg::Static => {
                    // Cache the latest raw frame so subpixel differences that vanished during
                    // downscaling don't trigger repeated downscale + tile scans every tick.
                    let recycled = if let Some((prev, _, _, _)) = self.last.as_mut() {
                        let old = std::mem::replace(prev, frame);
                        Arc::try_unwrap(old).ok().map(|f| f.data)
                    } else {
                        Arc::try_unwrap(frame).ok().map(|f| f.data)
                    };
                    return Ok((None, recycled));
                }
                EncodedJpeg::FullJpeg { jpeg_bytes, .. } => {
                    (crate::stream::CODEC_JPEG, false, jpeg_bytes)
                }
                EncodedJpeg::TileDiff { payload, .. } => {
                    (crate::stream::CODEC_JPEG_TILES, true, payload)
                }
            };
            crate::stream::write_packet_ext_header(
                &mut bytes,
                profile,
                codec,
                host_cropped,
                (frame.width, frame.height),
                started,
                capture,
                encode.elapsed().as_micros() as u32,
            );
            let recycled = self.store_last(frame, profile, host_cropped);
            return Ok((
                Some(EncodedPacket {
                    bytes,
                    is_h264_delta: false,
                    is_tile_diff,
                }),
                recycled,
            ));
        }

        let bytes = JpegVideoPacket::encode_bgra(&frame, profile.width, profile.quality)
            .map_err(|e| e.to_string())?;
        let recycled = self.store_last(frame, profile, host_cropped);
        Ok((
            Some(EncodedPacket {
                bytes,
                is_h264_delta: false,
                is_tile_diff: false,
            }),
            recycled,
        ))
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn monitor_crop(topology: &DisplayTopology, monitor_id: u32) -> Option<(i32, i32, u32, u32)> {
    if monitor_id <= 1 {
        return None;
    }
    let m = topology.monitors.iter().find(|m| m.id == monitor_id)?;
    (m.width > 0 && m.height > 0).then_some((m.x, m.y, m.width, m.height))
}

enum LiveCaptureBackend {
    #[cfg(target_os = "windows")]
    Windows {
        capture: WindowsScreenCapture,
        topology: DisplayTopology,
        cache: FrameCache,
    },
    #[cfg(target_os = "linux")]
    LinuxX11 {
        capture: Box<X11LiveCapture>,
        topology: DisplayTopology,
        cache: FrameCache,
    },
    #[cfg(target_os = "linux")]
    LinuxWayland {
        session: Arc<WaylandLiveSession>,
        cache: FrameCache,
    },
    #[cfg(target_os = "android")]
    Unsupported,
}

enum LiveInjectorBackend {
    #[cfg(target_os = "windows")]
    Windows {
        injector: WindowsInputInjector,
        topology: DisplayTopology,
    },
    #[cfg(target_os = "linux")]
    LinuxX11 {
        injector: Box<X11LiveInjector>,
        topology: DisplayTopology,
    },
    #[cfg(target_os = "linux")]
    LinuxWayland { handle: WaylandInputHandle },
    #[cfg(target_os = "android")]
    Unsupported,
}

/// Independent host screen capture handle intended for a dedicated capture thread.
pub struct LiveHostCapture {
    inner: LiveCaptureBackend,
    stop_flag: Arc<AtomicBool>,
}

/// Independent host input injection handle with zero contention against capture.
pub struct LiveHostInjector {
    inner: LiveInjectorBackend,
}

/// Cloneable signal handle to abort host capture promptly during teardown.
#[derive(Clone)]
pub struct CaptureStopHandle {
    stop_flag: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    wayland: Option<Arc<WaylandLiveSession>>,
}

impl CaptureStopHandle {
    pub fn should_stop(&self) -> bool {
        self.stop_flag.load(Ordering::SeqCst)
    }

    /// Wakes a waiting Wayland raw-capture reader immediately (e.g. on PLI or profile change).
    pub fn wake_capture(&self) {
        #[cfg(target_os = "linux")]
        if let Some(session) = &self.wayland {
            session.wake();
        }
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(session) = &self.wayland {
            session.stop();
        }
    }
}

impl LiveHostRuntime {
    pub async fn start(
        scope: SessionScope,
        max_width: u32,
        quality: u8,
        restore_store_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "android")]
        {
            let _ = (scope, max_width, quality, restore_store_path);
            Err("Android devices are controller-only and cannot share their screen".to_string())
        }

        #[cfg(target_os = "windows")]
        {
            let _ = (scope, max_width, quality, restore_store_path);
            let mut capture = WindowsScreenCapture::new_live();
            // Verify at least one frame can be captured before advertising host readiness.
            let _ = capture.capture_frame()?;
            let injector = WindowsInputInjector::default();
            let topology = win_topology();
            Ok(Self::Windows {
                capture,
                injector,
                topology,
            })
        }

        #[cfg(target_os = "linux")]
        {
            let _ = (max_width, quality);
            let report = LinuxHostProbe::from_system();
            match report.display_server {
                DisplayServer::Wayland => {
                    match WaylandLiveSession::start_raw(scope, restore_store_path).await {
                        Ok(session) => Ok(Self::LinuxWayland { session }),
                        Err(wayland_err) => {
                            let lower = wayland_err.to_ascii_lowercase();
                            if lower.contains("cancelled") || lower.contains("denied") {
                                return Err(wayland_err);
                            }
                            if std::env::var("DISPLAY")
                                .ok()
                                .is_some_and(|d| !d.trim().is_empty())
                            {
                                if let (Ok(mut capture), Ok(injector)) =
                                    (X11LiveCapture::connect(), X11LiveInjector::connect())
                                {
                                    if capture.capture_frame().is_ok() {
                                        let topology = capture.topology();
                                        return Ok(Self::LinuxX11 {
                                            capture: Box::new(capture),
                                            injector: Box::new(injector),
                                            topology,
                                        });
                                    }
                                }
                            }
                            Err(wayland_err)
                        }
                    }
                }
                DisplayServer::X11 => {
                    let capture = X11LiveCapture::connect()?;
                    let injector = X11LiveInjector::connect()?;
                    let topology = capture.topology();
                    Ok(Self::LinuxX11 {
                        capture: Box::new(capture),
                        injector: Box::new(injector),
                        topology,
                    })
                }
                DisplayServer::Headless => {
                    Err("No Wayland or X11 display session detected on Linux host".to_string())
                }
            }
        }
    }

    pub fn topology(&self) -> DisplayTopology {
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows { topology, .. } => topology.clone(),
            #[cfg(target_os = "linux")]
            Self::LinuxX11 { topology, .. } => topology.clone(),
            #[cfg(target_os = "linux")]
            Self::LinuxWayland { session, .. } => session.topology(),
            #[cfg(target_os = "android")]
            Self::Unsupported => DisplayTopology::default(),
        }
    }

    /// Splits runtime into independent lock-free capture and input injection handles.
    pub fn split(self) -> (LiveHostCapture, LiveHostInjector) {
        let stop_flag = Arc::new(AtomicBool::new(false));
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows {
                capture,
                injector,
                topology,
            } => (
                LiveHostCapture {
                    inner: LiveCaptureBackend::Windows {
                        capture,
                        topology: topology.clone(),
                        cache: FrameCache::default(),
                    },
                    stop_flag,
                },
                LiveHostInjector {
                    inner: LiveInjectorBackend::Windows { injector, topology },
                },
            ),
            #[cfg(target_os = "linux")]
            Self::LinuxX11 {
                capture,
                injector,
                topology,
            } => (
                LiveHostCapture {
                    inner: LiveCaptureBackend::LinuxX11 {
                        capture,
                        topology: topology.clone(),
                        cache: FrameCache::default(),
                    },
                    stop_flag,
                },
                LiveHostInjector {
                    inner: LiveInjectorBackend::LinuxX11 { injector, topology },
                },
            ),
            #[cfg(target_os = "linux")]
            Self::LinuxWayland { session } => {
                let handle = session.input_handle();
                (
                    LiveHostCapture {
                        inner: LiveCaptureBackend::LinuxWayland {
                            session: Arc::new(session),
                            cache: FrameCache::default(),
                        },
                        stop_flag,
                    },
                    LiveHostInjector {
                        inner: LiveInjectorBackend::LinuxWayland { handle },
                    },
                )
            }
            #[cfg(target_os = "android")]
            Self::Unsupported => (
                LiveHostCapture {
                    inner: LiveCaptureBackend::Unsupported,
                    stop_flag,
                },
                LiveHostInjector {
                    inner: LiveInjectorBackend::Unsupported,
                },
            ),
        }
    }

    pub fn stop(&mut self) {
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows { capture, .. } => capture.stop(),
            #[cfg(target_os = "linux")]
            Self::LinuxX11 { capture, .. } => capture.stop(),
            #[cfg(target_os = "linux")]
            Self::LinuxWayland { session, .. } => session.stop(),
            #[cfg(target_os = "android")]
            Self::Unsupported => {}
        }
    }
}

impl LiveHostCapture {
    pub fn stop_handle(&self) -> CaptureStopHandle {
        CaptureStopHandle {
            stop_flag: Arc::clone(&self.stop_flag),
            #[cfg(target_os = "linux")]
            wayland: match &self.inner {
                LiveCaptureBackend::LinuxWayland { session, .. } => Some(Arc::clone(session)),
                _ => None,
            },
        }
    }

    pub fn should_stop(&self) -> bool {
        self.stop_flag.load(Ordering::SeqCst)
    }

    /// Refreshes display topology on X11/Windows and returns `Some(new_topo)` if layout changed.
    pub(crate) fn refresh_topology(&mut self) -> Option<DisplayTopology> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            LiveCaptureBackend::Windows { topology, .. } => {
                let next = win_topology();
                if next != *topology {
                    *topology = next.clone();
                    return Some(next);
                }
                None
            }
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxX11 {
                capture, topology, ..
            } => {
                let next = capture.topology();
                if next != *topology {
                    *topology = next.clone();
                    return Some(next);
                }
                None
            }
            _ => None,
        }
    }

    /// Captures and encodes a frame, supporting event-driven static skipping (`XDamage`/DXGI),
    /// host-side single-monitor cropping, H.264 P-frames, and `NDVT` tile-diff JPEG patches.
    pub(crate) fn capture_packet(
        &mut self,
        profile: crate::stream::Profile,
        interval: std::time::Duration,
        force_keyframe: bool,
    ) -> Result<Option<EncodedPacket>, String> {
        #[cfg(not(target_os = "android"))]
        let started = Instant::now();
        #[cfg(not(target_os = "linux"))]
        let _ = interval;
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            LiveCaptureBackend::Windows {
                capture,
                topology,
                cache,
            } => {
                let crop = monitor_crop(topology, profile.monitor_id);
                let host_cropped = crop.is_some();
                let force = force_keyframe || cache.needs_refresh(profile, host_cropped);
                let (pkt, recycled) = match capture.capture_region(crop, force)? {
                    Some(frame) => {
                        let skip_cmp = !force && capture.last_capture_event_driven();
                        cache.encode_ext(
                            frame,
                            profile,
                            started,
                            host_cropped,
                            force_keyframe,
                            skip_cmp,
                        )?
                    }
                    None if force => {
                        cache.reencode_last(profile, started, host_cropped, force_keyframe)?
                    }
                    None => (None, None),
                };
                if let Some(buf) = recycled {
                    capture.recycle_buffer(buf);
                }
                Ok(pkt)
            }
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxX11 {
                capture,
                topology,
                cache,
            } => {
                let crop = monitor_crop(topology, profile.monitor_id);
                let host_cropped = crop.is_some();
                let force = force_keyframe || cache.needs_refresh(profile, host_cropped);
                let (pkt, recycled) = match capture.capture_region(crop, force)? {
                    Some(frame) => {
                        let skip_cmp = !force && capture.has_event_driven_damage();
                        cache.encode_ext(
                            frame,
                            profile,
                            started,
                            host_cropped,
                            force_keyframe,
                            skip_cmp,
                        )?
                    }
                    None if force => {
                        cache.reencode_last(profile, started, host_cropped, force_keyframe)?
                    }
                    None => (None, None),
                };
                if let Some(buf) = recycled {
                    capture.recycle_buffer(buf);
                }
                Ok(pkt)
            }
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxWayland { session, cache } => {
                let force = force_keyframe || cache.needs_refresh(profile, false);
                let (pkt, recycled) = match session.next_raw(interval)? {
                    Some(frame) => {
                        let age = crate::stream::now().saturating_sub(frame.pts_ms).min(1000);
                        let cap_started = Instant::now()
                            .checked_sub(Duration::from_millis(age))
                            .unwrap_or_else(Instant::now);
                        cache.encode_ext(
                            frame,
                            profile,
                            cap_started,
                            false,
                            force_keyframe,
                            false,
                        )?
                    }
                    None if force => {
                        cache.reencode_last(profile, started, false, force_keyframe)?
                    }
                    None => (None, None),
                };
                if let Some(buf) = recycled {
                    session.recycle_buffer(buf);
                }
                Ok(pkt)
            }
            #[cfg(target_os = "android")]
            LiveCaptureBackend::Unsupported => {
                let _ = (profile, force_keyframe);
                Err("host capture unsupported on Android".into())
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            LiveCaptureBackend::Windows { capture, .. } => capture.stop(),
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxX11 { capture, .. } => capture.stop(),
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxWayland { session, .. } => session.stop(),
            #[cfg(target_os = "android")]
            LiveCaptureBackend::Unsupported => {}
        }
    }
}

impl LiveHostInjector {
    pub fn update_topology(&mut self, new_topology: DisplayTopology) {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            LiveInjectorBackend::Windows { topology, .. } => *topology = new_topology,
            #[cfg(target_os = "linux")]
            LiveInjectorBackend::LinuxX11 { topology, .. } => *topology = new_topology,
            _ => {
                let _ = new_topology;
            }
        }
    }

    pub async fn inject_input(&mut self, event: &RemoteInputEvent) -> Result<(), String> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            LiveInjectorBackend::Windows { injector, topology } => injector.inject(event, topology),
            #[cfg(target_os = "linux")]
            LiveInjectorBackend::LinuxX11 { injector, topology } => {
                injector.inject(event, topology)
            }
            #[cfg(target_os = "linux")]
            LiveInjectorBackend::LinuxWayland { handle } => handle.inject_input(event).await,
            #[cfg(target_os = "android")]
            LiveInjectorBackend::Unsupported => {
                Err("host input unsupported on Android".to_string())
            }
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
mod frame_tests {
    use super::*;
    use novadesk_media::generate_test_pattern_bgra;

    #[test]
    fn tiny_changes_and_quality_updates_bypass_static_skip() {
        let mut cache = FrameCache::default();
        let profile = crate::stream::Profile::new(crate::config::VideoQuality::Balanced, None);
        let sharp = crate::stream::Profile::new(crate::config::VideoQuality::Sharp, None);
        let mut frame = generate_test_pattern_bgra(128, 72, 1);
        assert!(cache
            .encode(frame.clone(), profile, Instant::now())
            .unwrap()
            .is_some());
        frame.pts_ms += 30;
        assert!(cache
            .encode(frame.clone(), profile, Instant::now())
            .unwrap()
            .is_none());
        frame.data[1] ^= 255;
        assert!(cache
            .encode(frame.clone(), profile, Instant::now())
            .unwrap()
            .is_some());
        assert!(cache
            .encode(frame.clone(), sharp, Instant::now())
            .unwrap()
            .is_some());
        cache.last.as_mut().unwrap().3 -= Duration::from_secs(1);
        assert!(cache
            .encode(frame, sharp, Instant::now())
            .unwrap()
            .is_some());

        // Extended profile supports zero-copy re-encoding from cached Arc<RawFrame> on PLI/refresh.
        let ext = crate::stream::Profile::new_v2(
            crate::config::VideoQuality::Balanced,
            false,
            false,
            true,
            0,
            1,
        );
        let (reencoded, _) = cache
            .reencode_last(ext, Instant::now(), false, true)
            .unwrap();
        let reencoded = reencoded.expect("reencode_last should emit packet from cached frame");
        assert!(!reencoded.is_tile_diff);
        assert_eq!(reencoded.bytes[4], crate::stream::CODEC_JPEG);

        // Congestion quality downgrade at identical width must not force a full JPEG spike
        // on a static screen; small edits still emit a TileDiff patch.
        let degraded = crate::stream::Profile {
            quality: ext.quality.saturating_sub(8),
            fps: ext.fps.saturating_sub(10).max(10),
            tier: 1,
            ..ext
        };
        let (static_after_downgrade, recycled) = cache
            .encode_ext(
                generate_test_pattern_bgra(128, 72, 1),
                degraded,
                Instant::now(),
                false,
                false,
                false,
            )
            .unwrap();
        // Frame differs slightly from mutated pixel[1] -> emits TileDiff, not FullJpeg, and recycles buffer.
        assert!(recycled.is_some());
        let patch = static_after_downgrade.expect("expected TileDiff patch");
        assert!(patch.is_tile_diff);
        assert_eq!(patch.bytes[4], crate::stream::CODEC_JPEG_TILES);
    }
}
