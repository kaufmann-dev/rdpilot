//! Connects the real client to IronRDP's server on localhost: TLS without NLA, the picture,
//! and input arrive exactly as sent.

mod common;

use std::time::{Duration, Instant};

use common::{
    HEIGHT, Input, Server, ServerClipboardStateExt as _, WIDTH, bitmap, connect, connect_with,
    pattern, start_server,
};
use ironrdp_server::{DisplayUpdate, KeyboardEvent, MouseButton as ServerButton, MouseEvent};
use rdpilot::display::DesktopLayout;
use rdpilot::framebuffer::{GpuDirty, Rect};
use rdpilot::input::{self, MouseButton};
use rdpilot::keymap::{Combination, Layout, keystrokes};
use rdpilot::profile::{Profile, Security};
use rdpilot::session::{ClipboardMode, Session, SessionConfig, Status};

async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn picture_matches(session: &Session, rect: Rect, color: impl Fn(u32, u32) -> u32) -> bool {
    let fb = session.framebuffer.lock();
    if fb.width() != u32::from(WIDTH) || fb.height() != u32::from(HEIGHT) {
        return false;
    }
    (rect.y..rect.bottom()).all(|y| {
        (rect.x..rect.right())
            .all(|x| fb.pixels()[(y * fb.width() + x) as usize] & 0x00FF_FFFF == color(x, y))
    })
}

/// Collects what the server received until `done` is satisfied.
async fn received(server: &Server, mut done: impl FnMut(&[Input]) -> bool) -> Vec<Input> {
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(&seen) {
        assert!(
            Instant::now() < deadline,
            "the server never received the input: {seen:?}"
        );
        while let Ok(event) = server.input.try_recv() {
            seen.push(event);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    seen
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_session_shows_the_desktop_and_forwards_input() {
    let server = start_server();
    let session = connect(&server, Some(server.fingerprint.clone()));

    wait_for("the connection", || {
        let status = session.status();
        assert!(!status.is_finished(), "connection ended: {status:?}");
        status.is_connected()
    })
    .await;
    let full = Rect::new(0, 0, u32::from(WIDTH), u32::from(HEIGHT));
    wait_for("the first picture", || {
        picture_matches(&session, full, pattern)
    })
    .await;

    // A later update only changes its own region.
    session.framebuffer.lock().take_gpu_dirty();
    let sender = server.updates.lock().unwrap().clone().unwrap();
    sender
        .send(DisplayUpdate::Bitmap(bitmap(40, 30, 16, 8, |_, _| {
            0x00_12_34_56
        })))
        .unwrap();
    wait_for("the second picture", || {
        picture_matches(&session, Rect::new(40, 30, 16, 8), |_, _| 0x00_12_34_56)
    })
    .await;
    assert!(picture_matches(&session, Rect::new(0, 0, 40, 30), pattern));
    assert_ne!(session.framebuffer.lock().take_gpu_dirty(), GpuDirty::None);

    // Mouse.
    assert!(
        session
            .send(vec![
                input::mouse_move(10, 20),
                input::mouse_button(MouseButton::Left, true, 10, 20),
                input::mouse_button(MouseButton::Left, false, 10, 20),
            ])
            .await
    );
    received(&server, |seen| {
        seen.iter()
            .any(|e| matches!(e, Input::Mouse(MouseEvent::Move { x: 10, y: 20 })))
            && seen.iter().any(|e| {
                matches!(
                    e,
                    Input::Mouse(MouseEvent::Button {
                        x: 10,
                        y: 20,
                        button: ServerButton::Left,
                        pressed: false
                    })
                )
            })
    })
    .await;

    // Ctrl+Z on a German layout presses the key where US keyboards have Y.
    let undo = Combination::parse("ctrl+z", Layout::German).unwrap();
    assert!(session.send(undo.tap_events()).await);
    received(&server, |seen| {
        let pressed: Vec<u8> = seen
            .iter()
            .filter_map(|e| match e {
                Input::Keyboard(KeyboardEvent::Pressed { code, .. }) => Some(*code),
                _ => None,
            })
            .collect();
        pressed.ends_with(&[0x1D, 0x15])
    })
    .await;

    // Text goes as Unicode, independent of the layout.
    assert!(session.send(keystrokes("aä").concat()).await);
    received(&server, |seen| {
        let typed: Vec<u16> = seen
            .iter()
            .filter_map(|e| match e {
                Input::Keyboard(KeyboardEvent::UnicodePressed(unit)) => Some(*unit),
                _ => None,
            })
            .collect();
        typed == ['a' as u16, 'ä' as u16]
    })
    .await;

    session.disconnect();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_certificate_is_reported_with_its_fingerprint() {
    let server = start_server();
    let session = connect(&server, None);
    wait_for("the certificate question", || {
        session.status().is_finished()
    })
    .await;
    assert_eq!(
        session.status(),
        Status::UntrustedCertificate {
            endpoint: format!("127.0.0.1:{}", server.port),
            fingerprint: server.fingerprint.clone(),
            pinned: None,
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changed_certificate_is_reported_with_the_pinned_one() {
    let server = start_server();
    let pinned = "00".repeat(32);
    let session = connect(&server, Some(pinned.clone()));
    wait_for("the certificate question", || {
        session.status().is_finished()
    })
    .await;
    assert_eq!(
        session.status(),
        Status::UntrustedCertificate {
            endpoint: format!("127.0.0.1:{}", server.port),
            fingerprint: server.fingerprint.clone(),
            pinned: Some(pinned),
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_password_is_refused() {
    let server = start_server();
    let profile = Profile {
        host: "127.0.0.1".into(),
        port: server.port,
        domain: "CORP".into(),
        username: "agent".into(),
        security: Security::Tls,
        ..Profile::default()
    };
    let session = Session::start(
        &tokio::runtime::Handle::current(),
        SessionConfig {
            profile,
            password: "wrong".into(),
            layout: DesktopLayout::for_window(u32::from(WIDTH), u32::from(HEIGHT), 1.0),
            accepted_certificate: Some(server.fingerprint.clone()),
            clipboard: ClipboardMode::Off,
            shared_folder: None,
        },
        || {},
    )
    .0;
    wait_for("the refusal", || session.status().is_finished()).await;
    assert!(
        matches!(session.status(), Status::Failed(_)),
        "{:?}",
        session.status()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_reads_and_writes_the_remote_clipboard() {
    let server = start_server();
    let session = connect_with(
        &server,
        Some(server.fingerprint.clone()),
        ClipboardMode::Agent,
    );
    let hub = session
        .clipboard
        .clone()
        .expect("clipboard redirection is on");
    wait_for("the clipboard channel", || {
        assert!(!session.status().is_finished(), "{:?}", session.status());
        hub.is_ready()
    })
    .await;

    // Agent → remote.
    hub.write("from the agent".into()).await.unwrap();
    wait_for("the offer", || {
        server
            .clipboard
            .lock()
            .unwrap()
            .client_formats
            .contains(&ironrdp_cliprdr::pdu::ClipboardFormatId::CF_UNICODETEXT)
    })
    .await;
    server.clipboard.paste();
    wait_for("the pasted text", || {
        server.clipboard.lock().unwrap().received.as_deref() == Some("from the agent")
    })
    .await;

    // Remote → agent.
    let mut changes = hub.subscribe_remote_changes();
    server.clipboard.offer("from the remote");
    tokio::time::timeout(Duration::from_secs(10), changes.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hub.read().await.as_deref(), Ok("from the remote"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_folder_is_offered_without_breaking_the_connection() {
    let server = start_server();
    let folder = tempfile::tempdir().unwrap();
    let session = Session::start(
        &tokio::runtime::Handle::current(),
        SessionConfig {
            profile: common::profile(&server),
            password: "secret".into(),
            layout: DesktopLayout::for_window(u32::from(WIDTH), u32::from(HEIGHT), 1.0),
            accepted_certificate: Some(server.fingerprint.clone()),
            clipboard: ClipboardMode::Off,
            shared_folder: Some(folder.path().to_owned()),
        },
        || {},
    )
    .0;
    assert_eq!(session.shared_folder.as_deref(), Some(folder.path()));
    wait_for("the connection", || {
        assert!(!session.status().is_finished(), "{:?}", session.status());
        session.status().is_connected()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreachable_server_is_explained() {
    let mut server = start_server();
    // A port that was free a moment ago, so nothing listens there.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.port = free.local_addr().unwrap().port();
    drop(free);
    let session = connect(&server, None);
    wait_for("the failure", || session.status().is_finished()).await;
    let Status::Failed(message) = session.status() else {
        panic!("{:?}", session.status());
    };
    assert!(message.contains("os error"), "names no cause: {message}");
    assert!(message.contains("reachable"), "gives no hint: {message}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_automatic_reconnect_reports_the_desktop_size_it_came_back_with() {
    let mut server = start_server();
    // A relay in front of the server, to cut the connection like a network failure.
    let relay = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = server.port;
    server.port = relay.local_addr().unwrap().port();
    let (cut, mut cuts) = tokio::sync::mpsc::channel::<()>(1);
    tokio::spawn(async move {
        loop {
            let (mut client, _) = relay.accept().await.unwrap();
            let mut upstream = tokio::net::TcpStream::connect(("127.0.0.1", target))
                .await
                .unwrap();
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
                _ = cuts.recv() => {}
            }
        }
    });
    let session = connect(&server, Some(server.fingerprint.clone()));
    let full = Rect::new(0, 0, u32::from(WIDTH), u32::from(HEIGHT));
    wait_for("the first picture", || {
        picture_matches(&session, full, pattern)
    })
    .await;
    assert_eq!(session.state().restored_size, None);

    cut.send(()).await.unwrap();
    wait_for("the lost connection", || !session.status().is_connected()).await;
    wait_for("the reconnect", || {
        assert!(!session.status().is_finished(), "{:?}", session.status());
        session.status().is_connected()
    })
    .await;
    assert_eq!(session.state().restored_size, Some((WIDTH, HEIGHT)));
}
