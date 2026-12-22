//! One RDP connection: builds the IronRDP configuration from a profile, runs the client on the
//! Tokio runtime, and turns its output into framebuffer updates and session state.

use std::sync::{Arc, Mutex, MutexGuard};

use ironrdp_client::config::{ClipboardType, ConfigBuilder, Destination};
use ironrdp_client::output_channel::output_channel;
use ironrdp_client::rdp::{
    AutoReconnectDecision, RdpClient, RdpInputEvent, RdpInputSender, RdpOutputEvent,
};
use ironrdp_graphics::pointer::DecodedPointer;
use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_pdu::rdp::client_info::PerformanceFlags;
use ironrdp_session::GracefulDisconnectReason;
use smallvec::SmallVec;
use tokio::runtime::Handle;
use tracing::{debug, info, warn};

use crate::clipboard::{ClipboardHub, NativeClipboard};
use crate::display::DesktopLayout;
use crate::framebuffer::{Rect, SharedFramebuffer};
use crate::profile::{Profile, Security, fingerprint};

/// Most input events sent in one batch (a fast-path input PDU holds at most 255).
const MAX_EVENTS_PER_BATCH: usize = 200;
/// Output events the network side may queue before it waits for the consumer.
const OUTPUT_QUEUE: usize = 256;

/// What is needed to open a connection.
pub struct SessionConfig {
    pub profile: Profile,
    pub password: String,
    pub layout: DesktopLayout,
    /// Certificate fingerprint accepted for this server (pinned or trusted once).
    pub accepted_certificate: Option<String>,
    pub clipboard: ClipboardMode,
    /// Local folder shown to the remote computer as `\\tsclient\rdpilot`.
    pub shared_folder: Option<std::path::PathBuf>,
}

/// Which side of this computer the remote clipboard is connected to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardMode {
    /// No clipboard redirection.
    Off,
    /// Only the agent reads and writes the remote clipboard.
    Agent,
    /// The agent and this computer's clipboard. Start the session on the UI thread then: it
    /// owns the system clipboard.
    System,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Reconnecting {
        attempt: u32,
        maximum: u32,
    },
    /// The server's certificate is neither trusted by the system nor accepted before.
    UntrustedCertificate {
        endpoint: String,
        fingerprint: String,
        /// The fingerprint accepted before, when the certificate changed since.
        pinned: Option<String>,
    },
    Failed(String),
    /// The session ended; the reason, unless the user ended it.
    Disconnected(Option<String>),
}

impl Status {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected)
    }

    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            Self::UntrustedCertificate { .. } | Self::Failed(_) | Self::Disconnected(_)
        )
    }
}

/// The remote cursor's look.
#[derive(Clone, Debug, Default)]
pub enum Pointer {
    #[default]
    Default,
    Hidden,
    Bitmap(Arc<DecodedPointer>),
}

#[derive(Debug)]
pub struct SessionState {
    pub status: Status,
    pub pointer: Pointer,
    /// Increments whenever `pointer` changes, so the UI re-uploads its texture.
    pub pointer_version: u64,
    /// Last known cursor position in desktop pixels.
    pub pointer_position: Option<(u16, u16)>,
    /// The desktop size an automatic reconnect came back with, until the UI takes it. The client
    /// asks for the size of the first connection again, whatever the window's size is by now.
    pub restored_size: Option<(u16, u16)>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            status: Status::Connecting,
            pointer: Pointer::Default,
            pointer_version: 0,
            pointer_position: None,
            restored_size: None,
        }
    }
}

/// A running connection. Dropping it closes the connection.
pub struct Session {
    pub profile: Profile,
    pub framebuffer: SharedFramebuffer,
    /// The remote clipboard, when clipboard redirection is on.
    pub clipboard: Option<Arc<ClipboardHub>>,
    /// The folder offered to the remote computer.
    pub shared_folder: Option<std::path::PathBuf>,
    state: Arc<Mutex<SessionState>>,
    input: RdpInputSender,
}

impl Session {
    /// Starts connecting on `runtime`. `repaint` is called whenever something visible changed.
    /// The returned system clipboard has to stay alive, on this thread, as long as the session.
    pub fn start(
        runtime: &Handle,
        config: SessionConfig,
        repaint: impl Fn() + Send + Sync + 'static,
    ) -> (Arc<Self>, Option<NativeClipboard>) {
        let state = Arc::new(Mutex::new(SessionState::default()));
        let framebuffer = SharedFramebuffer::default();
        let seen_certificate = Arc::new(Mutex::new(None::<String>));
        let profile = config.profile.clone();
        let endpoint = profile.endpoint();
        let pinned = config.accepted_certificate.clone();

        let mut shared_folder = config.shared_folder.clone();
        let rdpdr =
            shared_folder
                .as_deref()
                .and_then(|folder| match crate::drive::factory(folder) {
                    Ok(factory) => Some(factory),
                    Err(error) => {
                        warn!(%error, "the shared folder is not available");
                        None
                    }
                });
        if rdpdr.is_none() {
            shared_folder = None;
        }
        let built = build_config(&config, rdpdr.is_some(), Arc::clone(&seen_certificate));
        let (output_sender, mut output) = output_channel(OUTPUT_QUEUE);
        let mut hub = None;
        let mut native = None;
        let (input, client) = match built {
            Ok(rdp_config) => {
                let mut client = RdpClient::new(rdp_config, output_sender)
                    .with_desktop_updates()
                    .with_auto_reconnect(5);
                if config.clipboard != ClipboardMode::Off {
                    let clipboard = ClipboardHub::new(client.input_sender());
                    let (system, factory) = if config.clipboard == ClipboardMode::System {
                        NativeClipboard::create(clipboard.native_proxy())
                    } else {
                        (None, NativeClipboard::none())
                    };
                    let stub = system.is_none();
                    client = client.with_cliprdr_backend_factory(clipboard.factory(factory, stub));
                    native = system;
                    hub = Some(clipboard);
                }
                if let Some(factory) = rdpdr {
                    client = client.with_rdpdr_backend_factory(factory);
                }
                (client.input_sender(), Some(client))
            }
            Err(error) => {
                lock(&state).status = Status::Failed(format!("{error:#}"));
                (RdpInputSender::channel(1).0, None)
            }
        };

        let session = Arc::new(Self {
            profile,
            framebuffer: framebuffer.clone(),
            clipboard: hub,
            shared_folder,
            state: Arc::clone(&state),
            input,
        });

        if let Some(client) = client {
            // The client future is not `Send` (its channel factories are not `Sync`), so it gets
            // a thread of its own that drives it on the shared runtime.
            let handle = runtime.clone();
            let spawned = std::thread::Builder::new()
                .name("rdp-session".into())
                .spawn(move || handle.block_on(client.run()));
            if let Err(error) = spawned {
                lock(&state).status =
                    Status::Failed(format!("could not start the session thread: {error}"));
            }
            let repaint = Arc::new(repaint);
            runtime.spawn(async move {
                while let Some(event) = output.recv().await {
                    let finished = handle_output(
                        event,
                        &state,
                        &framebuffer,
                        &seen_certificate,
                        &endpoint,
                        pinned.as_deref(),
                    );
                    repaint();
                    if finished {
                        break;
                    }
                }
                let mut state = lock(&state);
                if !state.status.is_finished() {
                    state.status = Status::Disconnected(None);
                }
                drop(state);
                repaint();
            });
        }
        (session, native)
    }

    pub fn state(&self) -> MutexGuard<'_, SessionState> {
        lock(&self.state)
    }

    pub fn status(&self) -> Status {
        self.state().status.clone()
    }

    /// Queues input without waiting. Returns false when the queue is full or closed.
    pub fn try_send(&self, events: Vec<FastPathInputEvent>) -> bool {
        events.chunks(MAX_EVENTS_PER_BATCH).all(|chunk| {
            self.input
                .try_send(RdpInputEvent::FastPath(SmallVec::from_slice(chunk)))
                .is_ok()
        })
    }

    /// Queues input, waiting while the queue is full. Returns false once the session is closed.
    pub async fn send(&self, events: Vec<FastPathInputEvent>) -> bool {
        for chunk in events.chunks(MAX_EVENTS_PER_BATCH) {
            let mut event = RdpInputEvent::FastPath(SmallVec::from_slice(chunk));
            loop {
                match self.input.try_send(event) {
                    Ok(()) => break,
                    Err(tokio::sync::mpsc::error::TrySendError::Full(returned)) => {
                        event = returned;
                        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return false,
                }
            }
        }
        true
    }

    /// Records where the cursor was moved to, for screenshots.
    pub fn set_pointer_position(&self, x: u16, y: u16) {
        self.state().pointer_position = Some((x, y));
    }

    /// Asks the server to follow a new window size.
    pub fn resize(&self, layout: DesktopLayout) {
        let _ = self.input.try_send(RdpInputEvent::Resize {
            width: layout.width,
            height: layout.height,
            scale_factor: layout.scale_factor,
            physical_size: Some(layout.physical_size),
        });
    }

    /// The input sender, for channels such as the clipboard.
    pub fn input_sender(&self) -> &RdpInputSender {
        &self.input
    }

    pub fn disconnect(&self) {
        self.input.request_graceful_close();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.input.request_close();
    }
}

fn lock(state: &Mutex<SessionState>) -> MutexGuard<'_, SessionState> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn client_name() -> String {
    let name: String = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "rdpilot".to_owned())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(15)
        .collect();
    if name.is_empty() {
        "rdpilot".to_owned()
    } else {
        name
    }
}

fn client_build() -> u32 {
    let mut parts = env!("CARGO_PKG_VERSION")
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    let (major, minor, patch) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    major * 100 + minor * 10 + patch
}

fn platform() -> MajorPlatformType {
    if cfg!(windows) {
        MajorPlatformType::WINDOWS
    } else if cfg!(target_os = "macos") {
        MajorPlatformType::MACINTOSH
    } else {
        MajorPlatformType::UNIX
    }
}

fn build_config(
    config: &SessionConfig,
    rdpdr: bool,
    seen_certificate: Arc<Mutex<Option<String>>>,
) -> anyhow::Result<ironrdp_client::config::Config> {
    let profile = &config.profile;
    let layout = config.layout;
    let accepted = config.accepted_certificate.clone();
    let callback: ironrdp_tls::CertificateValidationCallback =
        Arc::new(move |der: &[u8], endpoint: &str, problem: &str| {
            let seen = fingerprint(der);
            if accepted.as_deref() == Some(seen.as_str()) {
                return true;
            }
            info!(endpoint, problem, "server certificate is not trusted yet");
            *seen_certificate.lock().unwrap_or_else(|p| p.into_inner()) = Some(seen);
            false
        });

    let mut builder = ConfigBuilder::new()
        .with_destination(Destination::new(profile.endpoint())?)
        .with_username(profile.username.clone())
        .with_password(config.password.clone())
        .with_client_name(client_name())
        .with_client_build(client_build())
        // FreeRDP and IronRDP send the path of mstsc's control the same way.
        .with_client_dir(r"C:\Windows\System32\mstscax.dll")
        .with_platform(platform())
        .with_keyboard_layout(profile.keyboard_layout)
        .with_desktop_width(layout.width)
        .with_desktop_height(layout.height)
        .with_desktop_scale_factor(layout.scale_factor)
        .with_device_scale_factor(layout.device_scale_factor())
        .with_desktop_physical_size(layout.physical_size.0, layout.physical_size.1)
        .with_color_depth(32)
        .with_performance_flags(
            PerformanceFlags::ENABLE_FONT_SMOOTHING | PerformanceFlags::ENABLE_DESKTOP_COMPOSITION,
        )
        .with_compression(true)
        // Sharp picture: the graphics pipeline with its lossless codecs, never H.264.
        .with_graphics_pipeline(true)
        .with_h264_decoder(None)
        .with_server_pointer(true)
        .with_pointer_software_rendering(false)
        .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
        .with_certificate_validation_callback(callback)
        .with_clipboard(if config.clipboard != ClipboardMode::Off {
            ClipboardType::Enable
        } else {
            ClipboardType::Disable
        });
    if !profile.domain.trim().is_empty() {
        builder = builder.with_domain(profile.domain.trim().to_owned());
    }
    builder = match profile.security {
        Security::Nla => builder.with_tls(true).with_credssp(true),
        // TLS without CredSSP: the credentials log on at the Windows logon screen.
        Security::Tls => builder
            .with_tls(true)
            .with_credssp(false)
            .with_autologon(true),
    };
    if rdpdr {
        builder = builder.with_rdpdr(true);
    }
    builder.build()
}

/// Applies one output event. Returns true when the session is over.
fn handle_output(
    event: RdpOutputEvent,
    state: &Mutex<SessionState>,
    framebuffer: &SharedFramebuffer,
    seen_certificate: &Mutex<Option<String>>,
    endpoint: &str,
    pinned: Option<&str>,
) -> bool {
    match event {
        RdpOutputEvent::Connected | RdpOutputEvent::AutoReconnected => {
            info!("connected");
            lock(state).status = Status::Connected;
        }
        RdpOutputEvent::Image {
            buffer,
            width,
            height,
        } => {
            framebuffer
                .update(|fb| fb.replace(buffer, u32::from(width.get()), u32::from(height.get())));
        }
        RdpOutputEvent::DesktopUpdate(update) => {
            let (buffer, width, height, region) = update.into_parts();
            let rect = Rect::new(
                u32::from(region.left),
                u32::from(region.top),
                u32::from(region.right) - u32::from(region.left) + 1,
                u32::from(region.bottom) - u32::from(region.top) + 1,
            );
            framebuffer.update(|fb| {
                fb.apply(
                    &buffer,
                    u32::from(width.get()),
                    u32::from(height.get()),
                    rect,
                )
            });
        }
        RdpOutputEvent::DesktopSize(size) => {
            let mut state = lock(state);
            if matches!(state.status, Status::Reconnecting { .. }) {
                state.restored_size = Some((size.width, size.height));
            }
        }
        RdpOutputEvent::PointerDefault => set_pointer(state, Pointer::Default),
        RdpOutputEvent::PointerHidden => set_pointer(state, Pointer::Hidden),
        RdpOutputEvent::PointerBitmap(pointer) => set_pointer(state, Pointer::Bitmap(pointer)),
        RdpOutputEvent::PointerPosition { x, y } => lock(state).pointer_position = Some((x, y)),
        RdpOutputEvent::AutoReconnecting {
            attempt,
            maximum_attempts,
            response,
            ..
        } => {
            lock(state).status = Status::Reconnecting {
                attempt,
                maximum: maximum_attempts,
            };
            let _ = response.send(AutoReconnectDecision::Continue);
        }
        RdpOutputEvent::LogonError(info) => warn!(?info, "logon problem"),
        RdpOutputEvent::DisplayResizeFallback(reason) => warn!(
            ?reason,
            "the remote computer did not resize the desktop in the session; reconnecting at the new size"
        ),
        RdpOutputEvent::ConnectionFailure(error) => {
            let seen = seen_certificate
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            let mut state = lock(state);
            state.status = match seen {
                Some(fingerprint) => Status::UntrustedCertificate {
                    endpoint: endpoint.to_owned(),
                    fingerprint,
                    pinned: pinned.map(str::to_owned),
                },
                None => Status::Failed(describe_failure(&error.report().to_string())),
            };
            return true;
        }
        RdpOutputEvent::Terminated(result) => {
            let mut state = lock(state);
            if !state.status.is_finished() {
                state.status = match result {
                    Ok(reason) => {
                        info!(?reason, "session ended");
                        Status::Disconnected(match reason {
                            GracefulDisconnectReason::UserInitiated => None,
                            GracefulDisconnectReason::ServerInitiated => {
                                Some("The remote computer ended the session.".to_owned())
                            }
                            GracefulDisconnectReason::Other(reason) => Some(reason),
                        })
                    }
                    Err(error) => Status::Failed(describe_failure(&error.report().to_string())),
                };
            }
            return true;
        }
        other => debug!(event = ?std::mem::discriminant(&other), "unhandled output event"),
    }
    false
}

fn set_pointer(state: &Mutex<SessionState>, pointer: Pointer) {
    let mut state = lock(state);
    state.pointer = pointer;
    state.pointer_version += 1;
}

/// Turns IronRDP errors into something a user can act on.
fn describe_failure(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    let hint = if lower.contains("requires enhanced rdp security with credssp") {
        Some("The server uses Network Level Authentication: choose security \"NLA\".")
    } else if lower.contains("logon") || lower.contains("password") || lower.contains("credential")
    {
        Some("Check user name, domain and password.")
    } else if lower.contains("credssp") {
        Some("If the server does not use Network Level Authentication, choose security \"TLS\".")
    } else if lower.contains("tcp connect") {
        Some("Check the server address and that the computer is reachable.")
    } else {
        None
    };
    match hint {
        Some(hint) => format!("{error}\n\n{hint}"),
        None => error.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_say_what_to_do() {
        let hint = |error: &str| {
            describe_failure(error)
                .split_once("\n\n")
                .unwrap()
                .1
                .to_owned()
        };
        assert!(hint("[TCP connect] custom error, caused by: refused").contains("reachable"));
        assert!(
            hint("[negotiation failure] server requires Enhanced RDP Security with CredSSP")
                .contains("\"NLA\"")
        );
        assert!(hint("[CredSSP] CredSSP, caused by: LogonDenied: ").contains("password"));
        assert!(hint("[CredSSP] CredSSP, caused by: InvalidToken: ").contains("\"TLS\""));
    }
}
