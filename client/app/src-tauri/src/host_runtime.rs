use novadesk_domain::{DisplayTopology, RemoteInputEvent, SessionScope};
#[cfg(not(target_os = "android"))]
use novadesk_host::HostInputInjector;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use novadesk_media::codec::{frame_quick_hash, FrameSource, JpegVideoPacket};
#[cfg(target_os = "linux")]
use novadesk_platform_linux::{
    probe::LinuxHostProbe,
    wayland_live::WaylandLiveSession,
    x11_live::{X11LiveCapture, X11LiveInjector},
    DisplayServer,
};
#[cfg(target_os = "windows")]
use novadesk_platform_windows::{
    enumerate_topology as win_topology, WindowsInputInjector, WindowsScreenCapture,
};
use std::path::PathBuf;
#[cfg(not(target_os = "android"))]
use std::time::{Duration, Instant};

pub enum LiveHostRuntime {
    #[cfg(target_os = "windows")]
    Windows {
        capture: WindowsScreenCapture,
        injector: WindowsInputInjector,
        topology: DisplayTopology,
        last_hash: u64,
        last_sent_at: Option<Instant>,
    },
    #[cfg(target_os = "linux")]
    LinuxX11 {
        capture: Box<X11LiveCapture>,
        injector: Box<X11LiveInjector>,
        topology: DisplayTopology,
        last_hash: u64,
        last_sent_at: Option<Instant>,
    },
    #[cfg(target_os = "linux")]
    LinuxWayland { session: WaylandLiveSession },
    #[cfg(target_os = "android")]
    Unsupported,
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
                last_hash: 0,
                last_sent_at: None,
            })
        }

        #[cfg(target_os = "linux")]
        {
            let report = LinuxHostProbe::from_system();
            match report.display_server {
                DisplayServer::Wayland => {
                    match WaylandLiveSession::start(scope, max_width, quality, restore_store_path)
                        .await
                    {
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
                                            last_hash: 0,
                                            last_sent_at: None,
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
                        last_hash: 0,
                        last_sent_at: None,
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

    /// Captures and encodes a frame into an `NDVJ` JPEG packet, returning `Ok(None)` when
    /// an identical static frame was skipped within the 1s keyframe-refresh interval.
    pub fn capture_packet(
        &mut self,
        max_width: u32,
        quality: u8,
    ) -> Result<Option<Vec<u8>>, String> {
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows {
                capture,
                last_hash,
                last_sent_at,
                ..
            } => {
                let frame = capture.capture_frame()?;
                let h = frame_quick_hash(&frame.data);
                let refresh_due = last_sent_at
                    .map(|t| t.elapsed() >= Duration::from_secs(1))
                    .unwrap_or(true);
                if h == *last_hash && !refresh_due {
                    return Ok(None);
                }
                let pkt = JpegVideoPacket::encode_bgra(&frame, max_width, quality)
                    .map_err(|e| e.to_string())?;
                *last_hash = h;
                *last_sent_at = Some(Instant::now());
                Ok(Some(pkt))
            }
            #[cfg(target_os = "linux")]
            Self::LinuxX11 {
                capture,
                last_hash,
                last_sent_at,
                ..
            } => {
                let frame = capture.capture_frame()?;
                let h = frame_quick_hash(&frame.data);
                let refresh_due = last_sent_at
                    .map(|t| t.elapsed() >= Duration::from_secs(1))
                    .unwrap_or(true);
                if h == *last_hash && !refresh_due {
                    return Ok(None);
                }
                let pkt = JpegVideoPacket::encode_bgra(&frame, max_width, quality)
                    .map_err(|e| e.to_string())?;
                *last_hash = h;
                *last_sent_at = Some(Instant::now());
                Ok(Some(pkt))
            }
            #[cfg(target_os = "linux")]
            Self::LinuxWayland { session } => {
                session.next_encoded_packet(Duration::from_millis(20))
            }
            #[cfg(target_os = "android")]
            Self::Unsupported => Err("host capture unsupported on Android".to_string()),
        }
    }

    pub async fn inject_input(&mut self, event: &RemoteInputEvent) -> Result<(), String> {
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows {
                injector, topology, ..
            } => injector.inject(event, topology),
            #[cfg(target_os = "linux")]
            Self::LinuxX11 {
                injector, topology, ..
            } => injector.inject(event, topology),
            #[cfg(target_os = "linux")]
            Self::LinuxWayland { session, .. } => session.inject_input(event).await,
            #[cfg(target_os = "android")]
            Self::Unsupported => Err("host input unsupported on Android".to_string()),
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
