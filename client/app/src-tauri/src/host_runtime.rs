use novadesk_domain::{DisplayTopology, RemoteInputEvent, SessionScope};
#[cfg(not(target_os = "android"))]
use novadesk_host::HostInputInjector;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use novadesk_media::{
    codec::{FrameSource, JpegVideoPacket},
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
    last: Option<(Arc<RawFrame>, crate::stream::Profile, Instant)>,
    encoder: crate::hardware::HardwareEncoder,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl FrameCache {
    fn encode(
        &mut self,
        frame: RawFrame,
        profile: crate::stream::Profile,
        start: Instant,
    ) -> Result<Option<Vec<u8>>, String> {
        let capture = start.elapsed().as_micros() as u32;
        let encode = Instant::now();
        let started = crate::stream::now().saturating_sub(u64::from(capture) / 1000);
        if let Some((prev, old, sent)) = &self.last {
            if *old == profile
                && sent.elapsed() < Duration::from_secs(1)
                && prev.width == frame.width
                && prev.height == frame.height
                && prev.data == frame.data
            {
                return Ok(None);
            }
        }
        let frame = Arc::new(frame);
        let mut actual = profile;
        let hw = if profile.h264 {
            self.encoder.encode(&frame, profile.width, profile.quality)
        } else {
            self.encoder = Default::default();
            None
        };
        actual.h264 = hw.is_some();
        let bytes = match hw {
            Some(data) => data,
            None => JpegVideoPacket::encode_bgra(&frame, profile.width, profile.quality)
                .map_err(|e| e.to_string())?,
        };
        let packet = if profile.extended {
            let body = if actual.h264 {
                &bytes[..]
            } else {
                JpegVideoPacket::decode_header(&bytes)
                    .map_err(|e| e.to_string())?
                    .jpeg_data
            };
            crate::stream::packet(
                actual,
                (frame.width, frame.height),
                started,
                capture,
                encode.elapsed().as_micros() as u32,
                body,
            )
        } else {
            bytes
        };
        self.last = Some((frame, profile, Instant::now()));
        Ok(Some(packet))
    }
}

enum LiveCaptureBackend {
    #[cfg(target_os = "windows")]
    Windows {
        capture: WindowsScreenCapture,
        cache: FrameCache,
    },
    #[cfg(target_os = "linux")]
    LinuxX11 {
        capture: Box<X11LiveCapture>,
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

    /// Captures and encodes a frame into an `NDVJ` JPEG packet, returning `Ok(None)` when
    /// an identical static frame was skipped within the 1s keyframe-refresh interval.
    pub(crate) fn capture_packet(
        &mut self,
        profile: crate::stream::Profile,
        interval: std::time::Duration,
    ) -> Result<Option<Vec<u8>>, String> {
        #[cfg(not(target_os = "android"))]
        let started = Instant::now();
        #[cfg(not(target_os = "linux"))]
        let _ = interval;
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            LiveCaptureBackend::Windows { capture, cache } => {
                cache.encode(capture.capture_frame()?, profile, started)
            }
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxX11 { capture, cache } => {
                cache.encode(capture.capture_frame()?, profile, started)
            }
            #[cfg(target_os = "linux")]
            LiveCaptureBackend::LinuxWayland { session, cache } => {
                let Some(frame) = session.next_raw(interval)? else {
                    return Ok(None);
                };
                let age = crate::stream::now().saturating_sub(frame.pts_ms).min(1000);
                cache.encode(frame, profile, Instant::now() - Duration::from_millis(age))
            }
            #[cfg(target_os = "android")]
            LiveCaptureBackend::Unsupported => {
                let _ = profile;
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
        cache.last.as_mut().unwrap().2 -= Duration::from_secs(1);
        assert!(cache
            .encode(frame, sharp, Instant::now())
            .unwrap()
            .is_some());
    }
}
