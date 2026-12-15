//! A local RDP server (IronRDP's) for tests: TLS without NLA, a known picture, and a record of
//! the input it receives.
#![allow(dead_code)]

use std::num::{NonZeroU16, NonZeroUsize};
use std::path::Path;
use std::sync::{Arc, Mutex};

use ironrdp_cliprdr::backend::{ClipboardMessage, CliprdrBackend, CliprdrBackendFactory};
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp_core::{IntoOwned as _, impl_as_any};
use ironrdp_pdu::rdp::capability_sets::BitmapCodecs;
use ironrdp_server::{
    BitmapUpdate, CliprdrServerFactory, ConnectionSource, Credentials, DesktopSize, DisplayContext,
    DisplayUpdate, ExactMatchCredentialValidator, IncomingConnection, KeyboardEvent, MouseEvent,
    RdpServer, RdpServerDisplay, RdpServerDisplayUpdates, RdpServerInputHandler, ServerEvent,
    ServerEventSender, ServerResult, TlsIdentityCtx, TransportTls,
};
use rdpilot::display::DesktopLayout;
use rdpilot::profile::{Profile, Security, fingerprint};
use rdpilot::session::{ClipboardMode, Session, SessionConfig};
use tokio::sync::mpsc;

pub const WIDTH: u16 = 320;
pub const HEIGHT: u16 = 200;

/// A recognizable picture: every pixel differs from its neighbours.
pub fn pattern(x: u32, y: u32) -> u32 {
    ((x * 7) & 0xFF) << 16 | ((y * 5) & 0xFF) << 8 | ((x + y) & 0xFF)
}

pub fn bitmap(
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    color: impl Fn(u32, u32) -> u32,
) -> BitmapUpdate {
    let mut data = Vec::with_capacity(usize::from(width) * usize::from(height) * 4);
    for row in 0..u32::from(height) {
        for column in 0..u32::from(width) {
            data.extend_from_slice(&color(u32::from(x) + column, u32::from(y) + row).to_le_bytes());
        }
    }
    BitmapUpdate {
        x,
        y,
        width: NonZeroU16::new(width).unwrap(),
        height: NonZeroU16::new(height).unwrap(),
        format: ironrdp_graphics::image_processing::PixelFormat::BgrX32,
        data: data.into(),
        stride: NonZeroUsize::new(usize::from(width) * 4).unwrap(),
    }
}

pub type UpdateSlot = Arc<Mutex<Option<mpsc::UnboundedSender<DisplayUpdate>>>>;

struct Display {
    slot: UpdateSlot,
}

struct Updates {
    receiver: mpsc::UnboundedReceiver<DisplayUpdate>,
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        Ok(self.receiver.recv().await)
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Display {
    async fn size(&mut self) -> DesktopSize {
        DesktopSize {
            width: WIDTH,
            height: HEIGHT,
        }
    }

    async fn updates(
        &mut self,
        _ctx: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        let (sender, receiver) = mpsc::unbounded_channel();
        sender
            .send(DisplayUpdate::Bitmap(bitmap(0, 0, WIDTH, HEIGHT, pattern)))
            .expect("receiver is alive");
        *self.slot.lock().unwrap() = Some(sender);
        Ok(Box::new(Updates { receiver }))
    }
}

#[derive(Debug)]
pub enum Input {
    Keyboard(KeyboardEvent),
    Mouse(MouseEvent),
}

/// Optionally receives a copy of the keyboard input and mouse buttons as they arrive.
pub type InputTap = Arc<Mutex<Option<std::sync::mpsc::Sender<Input>>>>;

struct InputHandler(std::sync::mpsc::Sender<Input>, InputTap);

impl RdpServerInputHandler for InputHandler {
    fn keyboard(&mut self, event: KeyboardEvent) {
        if let Some(tap) = self.1.lock().unwrap().as_ref() {
            let copy = match &event {
                KeyboardEvent::Pressed {
                    code,
                    extended,
                    extended1,
                } => Some(KeyboardEvent::Pressed {
                    code: *code,
                    extended: *extended,
                    extended1: *extended1,
                }),
                KeyboardEvent::UnicodePressed(unit) => Some(KeyboardEvent::UnicodePressed(*unit)),
                _ => None,
            };
            if let Some(copy) = copy {
                let _ = tap.send(Input::Keyboard(copy));
            }
        }
        let _ = self.0.send(Input::Keyboard(event));
    }

    fn mouse(&mut self, event: MouseEvent) {
        if let Some(tap) = self.1.lock().unwrap().as_ref()
            && let MouseEvent::Button {
                x,
                y,
                button,
                pressed,
            } = &event
        {
            let _ = tap.send(Input::Mouse(MouseEvent::Button {
                x: *x,
                y: *y,
                button: *button,
                pressed: *pressed,
            }));
        }
        let _ = self.0.send(Input::Mouse(event));
    }
}

/// The server side of the clipboard: what the client offered and sent, and text to offer it.
#[derive(Default)]
pub struct ServerClipboardState {
    pub sender: Option<mpsc::UnboundedSender<ServerEvent>>,
    /// Formats the client last announced.
    pub client_formats: Vec<ClipboardFormatId>,
    /// Text the client sent in answer to a paste.
    pub received: Option<String>,
    /// Text the server offers.
    pub offered: Option<String>,
}

pub type ServerClipboard = Arc<Mutex<ServerClipboardState>>;

impl ServerClipboardStateExt for ServerClipboard {
    fn send(&self, message: ClipboardMessage) {
        let sender = self
            .lock()
            .unwrap()
            .sender
            .clone()
            .expect("the server set the event sender");
        sender.send(ServerEvent::Clipboard(message)).unwrap();
    }

    fn offer(&self, text: &str) {
        self.lock().unwrap().offered = Some(text.to_owned());
        self.send(ClipboardMessage::SendInitiateCopy(vec![
            ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
        ]));
    }

    fn paste(&self) {
        self.send(ClipboardMessage::SendInitiatePaste(
            ClipboardFormatId::CF_UNICODETEXT,
        ));
    }
}

pub trait ServerClipboardStateExt {
    fn send(&self, message: ClipboardMessage);
    /// Copies text on the server.
    fn offer(&self, text: &str);
    /// Asks the client for its clipboard text.
    fn paste(&self);
}

#[derive(Clone)]
struct ClipboardFactory(ServerClipboard);

impl CliprdrBackendFactory for ClipboardFactory {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(ServerBackend(self.0.clone()))
    }
}

impl ServerEventSender for ClipboardFactory {
    fn set_sender(&mut self, sender: mpsc::UnboundedSender<ServerEvent>) {
        self.0.lock().unwrap().sender = Some(sender);
    }
}

impl CliprdrServerFactory for ClipboardFactory {}

struct ServerBackend(ServerClipboard);

impl std::fmt::Debug for ServerBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerBackend")
    }
}

impl_as_any!(ServerBackend);

impl CliprdrBackend for ServerBackend {
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }

    fn on_ready(&mut self) {}

    fn on_request_format_list(&mut self) {}

    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        self.0.lock().unwrap().client_formats = available_formats.iter().map(|f| f.id).collect();
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let offered = self.0.lock().unwrap().offered.clone();
        let response = match offered {
            Some(text) if request.format == ClipboardFormatId::CF_UNICODETEXT => {
                FormatDataResponse::new_unicode_string(&text)
            }
            _ => FormatDataResponse::new_error(),
        };
        self.0
            .send(ClipboardMessage::SendFormatData(response.into_owned()));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        self.0.lock().unwrap().received = response.to_unicode_string().ok();
    }

    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _: LockDataId) {}

    fn on_unlock(&mut self, _: LockDataId) {}
}

pub struct Server {
    pub port: u16,
    pub fingerprint: String,
    pub updates: UpdateSlot,
    pub input: std::sync::mpsc::Receiver<Input>,
    pub clipboard: ServerClipboard,
    pub input_tap: InputTap,
    _certificates: tempfile::TempDir,
}

/// The server's listening socket. It is bound before the server thread starts, so a client
/// never connects before the server listens, however busy the computer is.
struct Listener(tokio::net::TcpListener);

#[async_trait::async_trait]
impl ConnectionSource for Listener {
    type Stream = tokio::net::TcpStream;

    async fn accept(&mut self) -> std::io::Result<Option<IncomingConnection<Self::Stream>>> {
        let (stream, peer) = self.0.accept().await?;
        stream.set_nodelay(true)?;
        Ok(Some(IncomingConnection::new(
            stream,
            TransportTls::Managed,
            Some(peer),
        )))
    }
}

pub fn write_identity(folder: &Path) -> (TlsIdentityCtx, String) {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert_path = folder.join("cert.pem");
    let key_path = folder.join("key.pem");
    std::fs::write(&cert_path, certified.cert.pem()).unwrap();
    std::fs::write(&key_path, certified.signing_key.serialize_pem()).unwrap();
    let identity = TlsIdentityCtx::init_from_paths(&cert_path, &key_path).unwrap();
    (identity, fingerprint(certified.cert.der()))
}

pub fn start_server() -> Server {
    if let Ok(filter) = std::env::var("RDPILOT_TEST_LOG") {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_test_writer()
            .try_init();
    }
    let certificates = tempfile::tempdir().unwrap();
    let (identity, fingerprint) = write_identity(certificates.path());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let updates: UpdateSlot = Arc::default();
    let (input_sender, input) = std::sync::mpsc::channel();
    let input_tap = InputTap::default();
    let handler = InputHandler(input_sender, Arc::clone(&input_tap));
    let clipboard = ServerClipboard::default();
    let clipboard_factory = ClipboardFactory(clipboard.clone());
    let display = Display {
        slot: Arc::clone(&updates),
    };
    let acceptor = identity.make_acceptor().unwrap();
    // The server is not `Send`, so it runs on a thread of its own.
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let mut server = RdpServer::builder()
                .with_addr(([127, 0, 0, 1], port))
                .with_tls(acceptor)
                .with_input_handler(handler)
                .with_display_handler(display)
                // Plain bitmaps are lossless, so the picture can be compared exactly.
                .with_bitmap_codecs(BitmapCodecs(Vec::new()))
                .with_cliprdr_factory(Some(Box::new(clipboard_factory)))
                .with_credential_validator(Some(Arc::new(ExactMatchCredentialValidator::new(
                    Credentials {
                        username: "agent".into(),
                        password: "secret".into(),
                        domain: Some("CORP".into()),
                    },
                ))))
                .build();
            let mut listener = Listener(tokio::net::TcpListener::from_std(listener).unwrap());
            let _ = server.serve(&mut listener).await;
        });
    });
    Server {
        port,
        fingerprint,
        updates,
        input,
        clipboard,
        input_tap,
        _certificates: certificates,
    }
}

pub fn profile(server: &Server) -> Profile {
    Profile {
        name: "loopback".into(),
        host: "127.0.0.1".into(),
        port: server.port,
        domain: "CORP".into(),
        username: "agent".into(),
        security: Security::Tls,
        keyboard_layout: 0x0407,
        remember_password: false,
        ..Profile::default()
    }
}

pub fn connect(server: &Server, accepted: Option<String>) -> Arc<Session> {
    connect_with(server, accepted, ClipboardMode::Off)
}

pub fn connect_with(
    server: &Server,
    accepted: Option<String>,
    clipboard: ClipboardMode,
) -> Arc<Session> {
    let profile = profile(server);
    Session::start(
        &tokio::runtime::Handle::current(),
        SessionConfig {
            profile,
            password: "secret".into(),
            layout: DesktopLayout::for_window(u32::from(WIDTH), u32::from(HEIGHT), 1.0),
            accepted_certificate: accepted,
            clipboard,
            shared_folder: None,
        },
        || {},
    )
    .0
}
