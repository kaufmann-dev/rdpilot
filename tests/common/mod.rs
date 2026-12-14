//! A local RDP server (IronRDP's) for tests: TLS without NLA, a known picture, and a record of
//! the input it receives.
#![allow(dead_code)]

use std::num::{NonZeroU16, NonZeroUsize};
use std::path::Path;
use std::sync::{Arc, Mutex};

use ironrdp_pdu::rdp::capability_sets::BitmapCodecs;
use ironrdp_server::{
    BitmapUpdate, Credentials, DesktopSize, DisplayContext, DisplayUpdate,
    ExactMatchCredentialValidator, KeyboardEvent, MouseEvent, RdpServer, RdpServerDisplay,
    RdpServerDisplayUpdates, RdpServerInputHandler, ServerResult, TlsIdentityCtx,
};
use rdpilot::display::DesktopLayout;
use rdpilot::profile::{Profile, Security, fingerprint};
use rdpilot::session::{Session, SessionConfig};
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

struct InputHandler(std::sync::mpsc::Sender<Input>);

impl RdpServerInputHandler for InputHandler {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let _ = self.0.send(Input::Keyboard(event));
    }

    fn mouse(&mut self, event: MouseEvent) {
        let _ = self.0.send(Input::Mouse(event));
    }
}

pub struct Server {
    pub port: u16,
    pub fingerprint: String,
    pub updates: UpdateSlot,
    pub input: std::sync::mpsc::Receiver<Input>,
    _certificates: tempfile::TempDir,
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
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
    let certificates = tempfile::tempdir().unwrap();
    let (identity, fingerprint) = write_identity(certificates.path());
    let port = free_port();
    let updates: UpdateSlot = Arc::default();
    let (input_sender, input) = std::sync::mpsc::channel();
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
                .with_input_handler(InputHandler(input_sender))
                .with_display_handler(display)
                // Plain bitmaps are lossless, so the picture can be compared exactly.
                .with_bitmap_codecs(BitmapCodecs(Vec::new()))
                .with_credential_validator(Some(Arc::new(ExactMatchCredentialValidator::new(
                    Credentials {
                        username: "agent".into(),
                        password: "secret".into(),
                        domain: Some("CORP".into()),
                    },
                ))))
                .build();
            let _ = server.run().await;
        });
    });
    Server {
        port,
        fingerprint,
        updates,
        input,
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
    let profile = profile(server);
    Session::start(
        &tokio::runtime::Handle::current(),
        SessionConfig {
            profile,
            password: "secret".into(),
            layout: DesktopLayout::for_window(u32::from(WIDTH), u32::from(HEIGHT), 1.0),
            accepted_certificate: accepted,
            clipboard: None,
            rdpdr: None,
        },
        || {},
    )
}
