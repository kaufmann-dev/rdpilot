//! Drives the real app without a window against a local RDP server and checks that the remote
//! desktop reaches the screen pixel for pixel, at normal and HiDPI scaling.
//! `RDPILOT_PICTURES=<folder>` saves what it looks like.

mod common;

use std::time::{Duration, Instant};

use common::{HEIGHT, Input, Server, WIDTH, pattern, profile, start_server};
use egui::{Event, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use ironrdp_server::KeyboardEvent;
use rdpilot::app::App;
use rdpilot::profile::{Profile, Store};

/// Window size in device pixels; larger than the test server's fixed desktop, which is then
/// shown 1:1 in the middle.
const WINDOW: (u32, u32) = (900, 600);

struct Fixture {
    server: Server,
    _runtime: tokio::runtime::Runtime,
    _settings: tempfile::TempDir,
    harness: Harness<'static, App>,
}

fn start_app(
    pixels_per_point: f32,
    store: Store,
) -> (tokio::runtime::Runtime, Harness<'static, App>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let handle = runtime.handle().clone();
    let harness = Harness::builder()
        .with_size(vec2(WINDOW.0 as f32, WINDOW.1 as f32) / pixels_per_point)
        .with_pixels_per_point(pixels_per_point)
        .wgpu()
        .build_eframe(move |cc| App::new(cc, handle, Some(store)).unwrap());
    (runtime, harness)
}

/// Sends keyboard input the way eframe does; the harness skips this hook.
fn press_keys(harness: &mut Harness<'_, App>, events: Vec<Event>) {
    let ctx = harness.ctx.clone();
    let mut input = egui::RawInput {
        events,
        ..Default::default()
    };
    eframe::App::raw_input_hook(harness.state_mut(), &ctx, &mut input);
}

fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

/// Saves what the window looks like to `RDPILOT_PICTURES`, if set.
fn picture(harness: &mut Harness<'_, App>, name: &str) {
    if let Some(folder) = std::env::var_os("RDPILOT_PICTURES") {
        harness
            .render()
            .unwrap()
            .save(std::path::Path::new(&folder).join(name))
            .unwrap();
    }
}

/// Opens the saved connection through the start screen and the password dialog; with
/// `fixed_size`, the connection asks for a fixed desktop size.
fn connect_through_ui(pixels_per_point: f32, fixed_size: bool) -> Fixture {
    let server = start_server();
    let settings = tempfile::tempdir().unwrap();
    let store = Store::at(settings.path());
    let saved = Profile {
        fixed_size,
        ..profile(&server)
    };
    store.save_profiles(std::slice::from_ref(&saved)).unwrap();
    store
        .pin_certificate(&saved.endpoint(), &server.fingerprint)
        .unwrap();
    let (runtime, mut harness) = start_app(pixels_per_point, store);
    harness.run();
    picture(&mut harness, &format!("start-{pixels_per_point}x.png"));

    harness
        .get_by_label(&format!("Connect {}", saved.display_name()))
        .click();
    harness.run();
    harness.get_by_label(&format!("Connect to {}", saved.display_name()));
    picture(&mut harness, &format!("password-{pixels_per_point}x.png"));
    harness.event(Event::Text("secret".into()));
    harness.run();
    harness.get_by_label("Connect").click();
    // A spinner shows while connecting, so the UI never settles: step instead of run.
    harness.step();

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.step();
        let ready = harness.state().session().is_some_and(|session| {
            let status = session.status();
            assert!(!status.is_finished(), "connection ended: {status:?}");
            status.is_connected() && session.framebuffer.lock().frame() > 0
        });
        if ready {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the desktop never arrived: {:?}",
            harness
                .state()
                .session()
                .map(|session| (session.status(), session.framebuffer.lock().frame()))
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    harness.run_steps(3);
    Fixture {
        server,
        _runtime: runtime,
        _settings: settings,
        harness,
    }
}

/// Checks that every remote pixel fills exactly a `zoom` × `zoom` block of device pixels in the
/// middle of the window, with the black canvas around it.
fn assert_sharp(fixture: &mut Fixture, zoom: u32) {
    // Keep the remote cursor, which is drawn at the mouse, out of the compared area.
    fixture
        .harness
        .event(Event::PointerMoved(egui::pos2(5.0, 300.0)));
    fixture.harness.run_steps(2);
    let picture = fixture.harness.render().unwrap();
    assert_eq!((picture.width(), picture.height()), WINDOW);
    let (width, height) = (u32::from(WIDTH) * zoom, u32::from(HEIGHT) * zoom);
    let left = (WINDOW.0 - width) / 2;
    let top = (WINDOW.1 - height) / 2;
    let mut wrong = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let [r, g, b, _] = picture.get_pixel(left + x, top + y).0;
            let shown = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            let sent = pattern(x / zoom, y / zoom);
            if shown != sent {
                wrong.push((x, y, shown, sent));
            }
        }
    }
    if let Some(folder) = std::env::var_os("RDPILOT_PICTURES") {
        picture
            .save(std::path::Path::new(&folder).join("desktop.png"))
            .unwrap();
    }
    assert!(
        wrong.is_empty(),
        "{} pixels differ from what the server sent, between {:?} and {:?}",
        wrong.len(),
        wrong.iter().map(|w| (w.0, w.1)).min(),
        wrong.iter().map(|w| (w.0, w.1)).max()
    );
    // Around the desktop is the black canvas, so nothing was stretched.
    assert_eq!(picture.get_pixel(left - 1, top + 10).0[..3], [0, 0, 0]);
    assert_eq!(picture.get_pixel(left + width, top + 10).0[..3], [0, 0, 0]);
}

#[test]
fn desktop_is_shown_pixel_for_pixel() {
    let mut fixture = connect_through_ui(1.0, false);
    assert_sharp(&mut fixture, 1);
}

#[test]
fn hidpi_desktop_is_shown_pixel_for_pixel() {
    // At 200 % every remote pixel must still land on exactly one device pixel.
    let mut fixture = connect_through_ui(2.0, false);
    assert_sharp(&mut fixture, 1);
}

#[test]
fn fixed_size_desktop_is_shown_at_display_scaling() {
    // A fixed desktop runs at 100 %, so at 200 % each remote pixel covers 2 × 2 device pixels.
    let mut fixture = connect_through_ui(2.0, true);
    assert_sharp(&mut fixture, 2);
}

#[test]
fn start_screen_offers_a_new_connection() {
    let settings = tempfile::tempdir().unwrap();
    let (_runtime, mut harness) = start_app(1.0, Store::at(settings.path()));
    harness.run();
    harness.get_by_label("No connections yet");
    picture(&mut harness, "empty.png");
    harness
        .get_all_by_label("New connection…")
        .next()
        .unwrap()
        .click();
    harness.run();
    harness.get_by_label("Save");
    harness.get_by_label("TLS").click();
    harness.run();
    // Choosing TLS keeps the form open and explains it.
    harness.get_by_label("Save");
    harness.get_by_label_contains("you sign in at the Windows logon screen");
    // A fixed desktop size says what it means for the agent's screenshots.
    harness.get_by_label("Fixed").scroll_to_me();
    harness.run();
    harness.get_by_label("Fixed").click();
    harness.run();
    harness
        .get_by_label_contains("Agent screenshots show every pixel as it is")
        .scroll_to_me();
    harness.run();
    picture(&mut harness, "editor.png");
}

#[test]
fn escape_closes_the_editor() {
    let settings = tempfile::tempdir().unwrap();
    let (_runtime, mut harness) = start_app(1.0, Store::at(settings.path()));
    harness.run();
    harness
        .get_all_by_label("New connection…")
        .next()
        .unwrap()
        .click();
    harness.run();
    harness.get_by_label("Save");
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Save").is_none());
}

#[test]
fn deleting_a_connection_asks_first() {
    let settings = tempfile::tempdir().unwrap();
    let store = Store::at(settings.path());
    let saved = Profile {
        name: "Work PC".into(),
        host: "pc.example.test".into(),
        remember_password: false,
        ..Profile::default()
    };
    store.save_profiles(std::slice::from_ref(&saved)).unwrap();
    let (_runtime, mut harness) = start_app(1.0, store.clone());
    harness.run();
    harness.get_by_label("Delete").click();
    harness.run();
    harness.get_by_label("Delete Work PC?");
    picture(&mut harness, "delete.png");
    assert_eq!(store.profiles().unwrap().len(), 1, "deleted without asking");
    // The dialog's button comes after the row's.
    harness.get_all_by_label("Delete").last().unwrap().click();
    harness.run();
    assert!(store.profiles().unwrap().is_empty());
    harness.get_by_label("No connections yet");
}

#[test]
fn an_unknown_certificate_is_trusted_from_its_card() {
    let server = start_server();
    let settings = tempfile::tempdir().unwrap();
    let store = Store::at(settings.path());
    let saved = profile(&server);
    store.save_profiles(std::slice::from_ref(&saved)).unwrap();
    let (_runtime, mut harness) = start_app(1.0, store.clone());
    harness.run();
    harness
        .get_by_label(&format!("Connect {}", saved.display_name()))
        .click();
    harness.run();
    harness.event(Event::Text("secret".into()));
    harness.run();
    harness.get_by_label("Connect").click();

    let deadline = Instant::now() + Duration::from_secs(20);
    while harness
        .query_by_label("Unknown server certificate")
        .is_none()
    {
        assert!(
            Instant::now() < deadline,
            "the certificate was never questioned"
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    harness.run_steps(2);
    picture(&mut harness, "certificate.png");
    harness.get_by_label("Always trust").click();
    while !harness
        .state()
        .session()
        .is_some_and(|session| session.status().is_connected())
    {
        assert!(Instant::now() < deadline, "trusting did not connect");
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        store.pinned_certificate(&saved.endpoint()),
        Some(server.fingerprint.clone())
    );
    std::mem::forget(server);
}

#[test]
fn a_changed_certificate_is_shown_as_a_warning() {
    let server = start_server();
    let settings = tempfile::tempdir().unwrap();
    let store = Store::at(settings.path());
    let saved = profile(&server);
    store.save_profiles(std::slice::from_ref(&saved)).unwrap();
    let old_pin = "00".repeat(32);
    store.pin_certificate(&saved.endpoint(), &old_pin).unwrap();
    let (_runtime, mut harness) = start_app(1.0, store.clone());
    harness.run();
    harness
        .get_by_label(&format!("Connect {}", saved.display_name()))
        .click();
    harness.run();
    harness.event(Event::Text("secret".into()));
    harness.run();
    harness.get_by_label("Connect").click();

    let deadline = Instant::now() + Duration::from_secs(20);
    while harness
        .query_by_label("Server certificate changed")
        .is_none()
    {
        assert!(
            Instant::now() < deadline,
            "the changed certificate was never flagged"
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    harness.run_steps(2);
    picture(&mut harness, "certificate-changed.png");
    harness.get_by_label("Cancel").click();
    while harness.state().session().is_some() {
        assert!(
            Instant::now() < deadline,
            "cancelling did not close the session"
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(store.pinned_certificate(&saved.endpoint()), Some(old_pin));
    std::mem::forget(server);
}

#[test]
fn stopping_the_agent_shows_that_it_is_paused() {
    let mut fixture = connect_through_ui(1.0, false);
    // The toolbar appears at the top edge above it.
    fixture
        .harness
        .event(Event::PointerMoved(pos2(WINDOW.0 as f32 / 2.0, 2.0)));
    fixture.harness.run_steps(3);
    fixture.harness.get_by_label("Stop agent").click();
    fixture.harness.run_steps(3);
    fixture.harness.get_by_label("Agent paused");
    fixture.harness.get_by_label("Allow agent");
    picture(&mut fixture.harness, "session.png");
    fixture.harness.get_by_label("Allow").click();
    fixture.harness.run_steps(3);
    assert!(fixture.harness.query_by_label("Agent paused").is_none());
}

#[test]
fn agent_setup_shows_how_to_register_the_mcp_server() {
    let settings = tempfile::tempdir().unwrap();
    let (_runtime, mut harness) = start_app(1.0, Store::at(settings.path()));
    harness.run();
    harness.get_by_label("Connect agent…").click();
    harness.run();
    harness.get_by_label("RDPilot is ready for the agent.");
    harness.get_by_label("Server command");
    harness.get_by_label_contains("\"mcpServers\"");
    // Both the server command and the JSON configuration point to it.
    assert_eq!(harness.get_all_by_label_contains("rdpilot-mcp").count(), 2);
    picture(&mut harness, "agent-setup.png");
}

#[test]
fn reconnecting_in_full_screen_can_leave_it_again() {
    let mut fixture = connect_through_ui(1.0, false);
    let harness = &mut fixture.harness;
    let modifiers = egui::Modifiers::CTRL | egui::Modifiers::ALT;
    press_keys(harness, vec![key(egui::Key::Enter, true, modifiers)]);
    harness.run_steps(2);
    harness.state().session().unwrap().disconnect();
    let deadline = Instant::now() + Duration::from_secs(20);
    while harness.query_by_label("Reconnect").is_none() {
        assert!(Instant::now() < deadline, "the session never ended");
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // The card is in its final place.
    harness.run_steps(3);
    harness.get_by_label("Reconnect").click();
    harness.step();
    while !harness
        .state()
        .session()
        .is_some_and(|session| session.status().is_connected())
    {
        assert!(
            Instant::now() < deadline,
            "never reconnected: {:?}",
            harness.state().session().map(|session| session.status())
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    harness.event(Event::PointerMoved(pos2(WINDOW.0 as f32 / 2.0, 2.0)));
    harness.run_steps(3);
    harness.get_by_label("Exit full screen");
}

#[test]
fn numpad_operators_type_their_character_on_a_german_remote() {
    let mut fixture = connect_through_ui(1.0, false);
    // As egui reports the numpad's 1 / - + *.
    let key = |name, pressed| key(name, pressed, egui::Modifiers::NONE);
    press_keys(
        &mut fixture.harness,
        vec![
            key(egui::Key::Num1, true),
            Event::Text("1".into()),
            key(egui::Key::Num1, false),
            key(egui::Key::Slash, true),
            Event::Text("/".into()),
            key(egui::Key::Slash, false),
            key(egui::Key::Minus, true),
            Event::Text("-".into()),
            key(egui::Key::Minus, false),
            key(egui::Key::Plus, true),
            Event::Text("+".into()),
            key(egui::Key::Plus, false),
            Event::Text("*".into()),
        ],
    );
    let expected = [
        (0x02, false),
        (0x35, true),
        (0x4A, false),
        (0x4E, false),
        (0x37, false),
    ];
    let mut keys = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while keys.len() < 2 * expected.len() {
        assert!(Instant::now() < deadline, "only {keys:?} arrived");
        while let Ok(event) = fixture.server.input.try_recv() {
            match event {
                Input::Keyboard(KeyboardEvent::Pressed { code, extended, .. }) => {
                    keys.push((code, extended, true));
                }
                Input::Keyboard(KeyboardEvent::Released { code, extended, .. }) => {
                    keys.push((code, extended, false));
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let expected: Vec<_> = expected
        .into_iter()
        .flat_map(|(code, extended)| [(code, extended, true), (code, extended, false)])
        .collect();
    assert_eq!(keys, expected);
}
