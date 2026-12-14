//! Drives the real app without a window against a local RDP server and checks that the remote
//! desktop reaches the screen pixel for pixel, at normal and HiDPI scaling.
//! `RDPILOT_PICTURES=<folder>` saves what it looks like.

mod common;

use std::time::{Duration, Instant};

use common::{HEIGHT, WIDTH, pattern, profile, start_server};
use egui::{Event, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use rdpilot::app::App;
use rdpilot::profile::Store;

/// Window size in device pixels; larger than the test server's fixed desktop, which is then
/// shown 1:1 in the middle.
const WINDOW: (u32, u32) = (900, 600);

struct Fixture {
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

/// Opens the saved connection through the start screen and the password dialog.
fn connect_through_ui(pixels_per_point: f32) -> Fixture {
    let server = start_server();
    let settings = tempfile::tempdir().unwrap();
    let store = Store::at(settings.path());
    let saved = profile(&server);
    store.save_profiles(std::slice::from_ref(&saved)).unwrap();
    store
        .pin_certificate(&saved.endpoint(), &server.fingerprint)
        .unwrap();
    let (runtime, mut harness) = start_app(pixels_per_point, store);
    harness.run();

    harness.get_by_label("Connect").click();
    harness.run();
    harness.get_by_label(&format!("Connect to {}", saved.display_name()));
    harness.event(Event::Text("secret".into()));
    harness.run();
    harness.get_all_by_label("Connect").last().unwrap().click();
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
    // The server keeps running on its own thread until the process ends.
    std::mem::forget(server);
    Fixture {
        _runtime: runtime,
        _settings: settings,
        harness,
    }
}

fn assert_sharp(fixture: &mut Fixture) {
    // Keep the remote cursor, which is drawn at the mouse, out of the compared area.
    fixture
        .harness
        .event(Event::PointerMoved(egui::pos2(5.0, 300.0)));
    fixture.harness.run_steps(2);
    let picture = fixture.harness.render().unwrap();
    assert_eq!((picture.width(), picture.height()), WINDOW);
    let left = (WINDOW.0 - u32::from(WIDTH)) / 2;
    let top = (WINDOW.1 - u32::from(HEIGHT)) / 2;
    let mut wrong = Vec::new();
    for y in 0..u32::from(HEIGHT) {
        for x in 0..u32::from(WIDTH) {
            let [r, g, b, _] = picture.get_pixel(left + x, top + y).0;
            let shown = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            if shown != pattern(x, y) {
                wrong.push((x, y, shown, pattern(x, y)));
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
    assert_eq!(
        picture.get_pixel(left + u32::from(WIDTH), top + 10).0[..3],
        [0, 0, 0]
    );
}

#[test]
fn desktop_is_shown_pixel_for_pixel() {
    let mut fixture = connect_through_ui(1.0);
    assert_sharp(&mut fixture);
}

#[test]
fn hidpi_desktop_is_shown_pixel_for_pixel() {
    // At 200 % every remote pixel must still land on exactly one device pixel.
    let mut fixture = connect_through_ui(2.0);
    assert_sharp(&mut fixture);
}

#[test]
fn start_screen_offers_a_new_connection() {
    let settings = tempfile::tempdir().unwrap();
    let (_runtime, mut harness) = start_app(1.0, Store::at(settings.path()));
    harness.run();
    harness.get_by_label("No connections yet");
    harness
        .get_all_by_label("New connection")
        .next()
        .unwrap()
        .click();
    harness.run();
    harness.get_by_label("Save");
    harness.get_by_label("TLS");
}

#[test]
fn claude_setup_shows_how_to_register_the_mcp_server() {
    let settings = tempfile::tempdir().unwrap();
    let (_runtime, mut harness) = start_app(1.0, Store::at(settings.path()));
    harness.run();
    harness.get_by_label("Connect Claude…").click();
    harness.run();
    harness.get_by_label("rdpilot is ready for the agent.");
    harness.get_by_label("Claude Code (terminal)");
    harness.get_by_label_contains("claude mcp add --scope user rdpilot -- ");
    // Both the Claude Code command and the Claude Desktop configuration point to it.
    assert_eq!(harness.get_all_by_label_contains("rdpilot-mcp").count(), 2);
}
