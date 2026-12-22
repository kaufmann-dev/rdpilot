//! The whole agent path: an MCP client calls the computer-use tools, which travel through the
//! control socket and the RDP connection to a local server.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::{Input, Server, ServerClipboardStateExt as _, bitmap, connect_with, start_server};
use ironrdp_server::{DisplayUpdate, KeyboardEvent, MouseButton as ServerButton, MouseEvent};
use rdpilot::agent::Agent;
use rdpilot::control::{self, endpoint::Endpoint};
use rdpilot::mcp::Bridge;
use rdpilot::screenshot::ScreenshotLimits;
use rdpilot::session::{ClipboardMode, Session};
use rmcp::ServiceExt as _;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};

/// The 17 members of Claude's computer-use toolset and rdpilot's additions.
const TOOLS: [&str; 20] = [
    "clipboard_read",
    "clipboard_write",
    "cursor_position",
    "double_click",
    "hold_key",
    "key",
    "left_click",
    "left_click_drag",
    "left_mouse_down",
    "left_mouse_up",
    "middle_click",
    "mouse_move",
    "right_click",
    "screenshot",
    "scroll",
    "status",
    "triple_click",
    "type",
    "wait",
    "zoom",
];

struct Fixture {
    server: Server,
    session: Arc<Session>,
    agent: Arc<Agent>,
    client: RunningService<RoleClient, ()>,
    _socket_folder: tempfile::TempDir,
}

fn test_endpoint(folder: &std::path::Path) -> Endpoint {
    #[cfg(unix)]
    {
        Endpoint {
            address: folder.join("agent.sock"),
        }
    }
    #[cfg(windows)]
    {
        let _ = folder;
        Endpoint {
            address: format!("rdpilot-test-{}-{}", std::process::id(), rand_suffix()).into(),
        }
    }
}

#[cfg(windows)]
fn rand_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

async fn setup() -> Fixture {
    let server = start_server();
    let session = connect_with(
        &server,
        Some(server.fingerprint.clone()),
        ClipboardMode::Agent,
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while !(session.status().is_connected()
        && session.framebuffer.lock().frame() > 0
        && session.clipboard.as_ref().is_some_and(|c| c.is_ready()))
    {
        assert!(!session.status().is_finished(), "{:?}", session.status());
        assert!(Instant::now() < deadline, "never connected");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let agent = Agent::new();
    agent.set_session(Some(Arc::clone(&session)));
    let folder = tempfile::tempdir().unwrap();
    let endpoint = control::serve_at(
        &tokio::runtime::Handle::current(),
        Arc::clone(&agent),
        test_endpoint(folder.path()),
    )
    .unwrap();

    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    let bridge = Bridge::for_endpoints(ScreenshotLimits::default(), vec![endpoint]);
    // On a runtime of its own with one thread, like in `rdpilot-mcp`.
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let running = bridge.serve(server_io).await.unwrap();
                let _ = running.waiting().await;
            });
    });
    let client = ().serve(client_io).await.unwrap();
    Fixture {
        server,
        session,
        agent,
        client,
        _socket_folder: folder,
    }
}

impl Fixture {
    async fn call(&self, tool: &'static str, arguments: Value) -> Value {
        let Value::Object(arguments) = arguments else {
            panic!("arguments must be an object");
        };
        let result = self
            .client
            .call_tool(CallToolRequestParams::new(tool).with_arguments(arguments))
            .await
            .unwrap();
        serde_json::to_value(result).unwrap()
    }

    async fn ok_text(&self, tool: &'static str, arguments: Value) -> String {
        let result = self.call(tool, arguments).await;
        assert_ne!(result["isError"], json!(true), "{tool} failed: {result}");
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    async fn image(&self, tool: &'static str, arguments: Value) -> image::RgbImage {
        let result = self.call(tool, arguments).await;
        assert_ne!(result["isError"], json!(true), "{tool} failed: {result}");
        let content = &result["content"][0];
        assert_eq!(content["type"], "image");
        assert_eq!(content["mimeType"], "image/png");
        let png = base64::engine::general_purpose::STANDARD
            .decode(content["data"].as_str().unwrap())
            .unwrap();
        image::load_from_memory(&png).unwrap().to_rgb8()
    }

    async fn wait_for_input(&self, mut done: impl FnMut(&[Input]) -> bool) {
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&seen) {
            assert!(
                Instant::now() < deadline,
                "server never got the input: {seen:?}"
            );
            while let Ok(event) = self.server.input.try_recv() {
                seen.push(event);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tools_match_the_computer_use_toolset() {
    let fixture = setup().await;
    let tools = fixture.client.list_all_tools().await.unwrap();
    let mut names: Vec<_> = tools.iter().map(|tool| tool.name.to_string()).collect();
    names.sort();
    assert_eq!(names, TOOLS);
    let schema = |name: &str| {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        serde_json::to_value(&*tool.input_schema).unwrap()
    };
    for (tool, parameter) in [
        ("left_click", "coordinate"),
        ("left_click", "text"),
        ("left_click_drag", "start_coordinate"),
        ("zoom", "region"),
        ("scroll", "scroll_direction"),
        ("scroll", "scroll_amount"),
        ("key", "repeat"),
        ("hold_key", "duration"),
        ("wait", "duration"),
        ("type", "text"),
    ] {
        assert!(
            schema(tool)["properties"].get(parameter).is_some(),
            "{tool} lacks {parameter}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_sees_and_controls_the_remote_desktop() {
    let fixture = setup().await;

    // The server's desktop (320 × 200) fits the screenshot limits, so it comes back as it is.
    let shot = fixture.image("screenshot", json!({})).await;
    assert_eq!(shot.dimensions(), (320, 200));
    let [r, g, b] = shot.get_pixel(5, 6).0;
    assert_eq!(
        u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
        common::pattern(5, 6)
    );

    assert_eq!(
        fixture
            .ok_text("left_click", json!({ "coordinate": [10, 20] }))
            .await,
        "OK"
    );
    fixture
        .wait_for_input(|seen| {
            seen.iter().any(|e| {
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
    assert_eq!(
        fixture.ok_text("cursor_position", json!({})).await,
        "X=10, Y=20"
    );

    // Ctrl+Z on the German remote layout is the key labelled Z, scancode 0x15.
    fixture.ok_text("key", json!({ "text": "ctrl+z" })).await;
    fixture
        .wait_for_input(|seen| {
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

    // Text arrives exactly and in order, one keystroke at a time rather than in a burst.
    let text = "The quick brown fox jumps, 0123456789: é😀";
    let started = Instant::now();
    fixture.ok_text("type", json!({ "text": text })).await;
    let keystrokes = text.chars().count() as u32;
    assert!(
        started.elapsed() >= Duration::from_millis(20) * keystrokes,
        "typed in {:?}",
        started.elapsed()
    );
    let expected: Vec<u16> = text.encode_utf16().collect();
    fixture
        .wait_for_input(|seen| {
            let typed: Vec<u16> = seen
                .iter()
                .filter_map(|e| match e {
                    Input::Keyboard(KeyboardEvent::UnicodePressed(unit)) => Some(*unit),
                    _ => None,
                })
                .collect();
            typed.ends_with(&expected)
        })
        .await;

    // A zoomed region is enlarged to the screenshot size.
    let zoom = fixture
        .image("zoom", json!({ "region": [0, 0, 31, 19] }))
        .await;
    assert_eq!(zoom.dimensions(), (320, 200));

    let status = fixture.ok_text("status", json!({})).await;
    assert!(status.contains("Agent control: on"), "{status}");
    assert!(status.contains("320×200"), "{status}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screenshot_waits_for_the_screen_to_settle() {
    let fixture = setup().await;
    // The "application" redraws a little after the click reaches it. Timed from the server, so
    // the test does not depend on how fast the tool call's answer travels back. The delay is short
    // because the screen settles 300 ms after the click was sent: the rest of that time is for the
    // click to reach the server and the picture to come back, which slow CI runners need.
    let sender = fixture.server.updates.lock().unwrap().clone().unwrap();
    let (tap, inputs) = std::sync::mpsc::channel::<Input>();
    fixture.server.input_tap.lock().unwrap().replace(tap);
    std::thread::spawn(move || {
        while let Ok(event) = inputs.recv_timeout(Duration::from_secs(10)) {
            if matches!(
                event,
                Input::Mouse(MouseEvent::Button { pressed: false, .. })
            ) {
                std::thread::sleep(Duration::from_millis(50));
                let _ = sender.send(DisplayUpdate::Bitmap(bitmap(200, 100, 40, 40, |_, _| {
                    0x00_FF_00_00
                })));
                break;
            }
        }
    });
    fixture
        .ok_text("left_click", json!({ "coordinate": [100, 100] }))
        .await;
    let shot = fixture.image("screenshot", json!({})).await;
    assert_eq!(
        shot.get_pixel(220, 120).0,
        [255, 0, 0],
        "the screenshot was taken too early"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clipboard_tools_reach_the_remote_clipboard() {
    let fixture = setup().await;
    fixture
        .ok_text("clipboard_write", json!({ "text": "agent text" }))
        .await;
    for _ in 0..500 {
        if fixture
            .server
            .clipboard
            .lock()
            .unwrap()
            .client_formats
            .contains(&ironrdp_cliprdr::pdu::ClipboardFormatId::CF_UNICODETEXT)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fixture.server.clipboard.paste();
    for _ in 0..500 {
        if fixture.server.clipboard.lock().unwrap().received.as_deref() == Some("agent text") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        fixture.server.clipboard.lock().unwrap().received.as_deref(),
        Some("agent text")
    );

    let mut changes = fixture
        .session
        .clipboard
        .as_ref()
        .unwrap()
        .subscribe_remote_changes();
    fixture.server.clipboard.offer("remote text");
    tokio::time::timeout(Duration::from_secs(10), changes.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fixture.ok_text("clipboard_read", json!({})).await,
        "remote text"
    );

    // A copy that the agent's last action made counts, although it arrives a moment later.
    fixture
        .ok_text("clipboard_write", json!({ "text": "agent text" }))
        .await;
    fixture.ok_text("key", json!({ "text": "ctrl+c" })).await;
    let clipboard = Arc::clone(&fixture.server.clipboard);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        clipboard.offer("copied text");
    });
    assert_eq!(
        fixture.ok_text("clipboard_read", json!({})).await,
        "copied text"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paused_agent_is_refused() {
    let fixture = setup().await;
    fixture.agent.set_enabled(false);
    let result = fixture
        .call("left_click", json!({ "coordinate": [1, 1] }))
        .await;
    assert_eq!(result["isError"], json!(true));
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("paused")
    );
    // Status still works, so the agent can see why.
    assert!(
        fixture
            .ok_text("status", json!({}))
            .await
            .contains("paused by the user")
    );
    fixture.agent.set_enabled(true);
    assert_eq!(
        fixture
            .ok_text("left_click", json!({ "coordinate": [1, 1] }))
            .await,
        "OK"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_running_app_the_agent_is_told_what_to_do() {
    let folder = tempfile::tempdir().unwrap();
    let (client_io, server_io) = tokio::io::duplex(1 << 16);
    let bridge = Bridge::for_endpoints(
        ScreenshotLimits::default(),
        vec![test_endpoint(folder.path())],
    );
    tokio::spawn(async move {
        let running = bridge.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    let result = client
        .call_tool(CallToolRequestParams::new("screenshot"))
        .await
        .unwrap();
    let result = serde_json::to_value(result).unwrap();
    assert_eq!(result["isError"], json!(true));
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not running")
    );
}

/// Key presses and releases by scancode, and left button changes as `0`, in order of arrival.
fn key_and_button_order(seen: &[Input]) -> Vec<(u8, bool)> {
    seen.iter()
        .filter_map(|event| match event {
            Input::Keyboard(KeyboardEvent::Pressed { code, .. }) => Some((*code, true)),
            Input::Keyboard(KeyboardEvent::Released { code, .. }) => Some((*code, false)),
            Input::Mouse(MouseEvent::Button {
                button: ServerButton::Left,
                pressed,
                ..
            }) => Some((0, *pressed)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modifiers_are_held_around_the_click() {
    let fixture = setup().await;
    let started = Instant::now();
    fixture
        .ok_text(
            "left_click",
            json!({ "coordinate": [10, 20], "text": "ctrl+shift" }),
        )
        .await;
    // Each of the two keys goes down and up with a pause of 20 ms, not all in one packet.
    assert!(
        started.elapsed() >= Duration::from_millis(80),
        "pressed in {:?}",
        started.elapsed()
    );
    let (ctrl, shift, button) = (0x1D, 0x2A, 0);
    fixture
        .wait_for_input(|seen| {
            key_and_button_order(seen).ends_with(&[
                (ctrl, true),
                (shift, true),
                (button, true),
                (button, false),
                (shift, false),
                (ctrl, false),
            ])
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_key_repeats_but_a_held_modifier_does_not() {
    let fixture = setup().await;
    let presses = |seen: &[Input], code: u8| {
        key_and_button_order(seen)
            .iter()
            .filter(|key| **key == (code, true))
            .count()
    };

    // Shift+A for a second: both stay down, and after half a second A repeats.
    let (shift, a) = (0x2A, 0x1E);
    fixture
        .ok_text("hold_key", json!({ "text": "shift+a", "duration": 1.0 }))
        .await;
    fixture
        .wait_for_input(|seen| {
            key_and_button_order(seen).ends_with(&[(a, true), (a, false), (shift, false)])
                && presses(seen, a) >= 3
                && presses(seen, shift) == 1
        })
        .await;

    // Shorter than the delay before repeating: pressed once.
    let b = 0x30;
    fixture
        .ok_text("hold_key", json!({ "text": "b", "duration": 0.2 }))
        .await;
    fixture
        .wait_for_input(|seen| {
            key_and_button_order(seen).ends_with(&[(b, true), (b, false)]) && presses(seen, b) == 1
        })
        .await;

    let ctrl = 0x1D;
    fixture
        .ok_text("hold_key", json!({ "text": "ctrl", "duration": 0.8 }))
        .await;
    fixture
        .wait_for_input(|seen| {
            key_and_button_order(seen).ends_with(&[(ctrl, true), (ctrl, false)])
                && presses(seen, ctrl) == 1
        })
        .await;
}

// One thread, so that the test's MCP client sends the calls in order: on several threads, tokio
// runs the task it spawned last first.
#[tokio::test]
async fn calls_sent_together_arrive_in_order() {
    let fixture = setup().await;
    // Sent at once, as an agent does with several tool calls in one message: each call goes out
    // when it is first polled, so poll them once in order before waiting for the answers.
    let mut calls: Vec<_> = ["a", "s", "d", "f", "g", "h", "j", "k"]
        .into_iter()
        .map(|name| Box::pin(fixture.ok_text("key", json!({ "text": name }))))
        .collect();
    std::future::poll_fn(|context| {
        for call in &mut calls {
            assert!(call.as_mut().poll(context).is_pending());
        }
        std::task::Poll::Ready(())
    })
    .await;
    for call in calls {
        call.await;
    }
    let pressed = |seen: &[Input]| -> Vec<u8> {
        key_and_button_order(seen)
            .into_iter()
            .filter_map(|(code, pressed)| pressed.then_some(code))
            .collect()
    };
    let expected = [0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25];
    let mut order = Vec::new();
    fixture
        .wait_for_input(|seen| {
            order = pressed(seen);
            order.len() >= expected.len()
        })
        .await;
    assert_eq!(order, expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_the_agent_releases_the_mouse_button() {
    let fixture = setup().await;
    let button = |seen: &[Input]| -> Vec<bool> {
        key_and_button_order(seen)
            .into_iter()
            .filter_map(|(code, pressed)| (code == 0).then_some(pressed))
            .collect()
    };

    // Stopped while a click holds the button.
    let (tap, inputs) = std::sync::mpsc::channel::<Input>();
    fixture.server.input_tap.lock().unwrap().replace(tap);
    let agent = Arc::clone(&fixture.agent);
    let stopper = std::thread::spawn(move || {
        inputs.recv_timeout(Duration::from_secs(10)).unwrap();
        agent.set_enabled(false);
    });
    fixture
        .call("left_click", json!({ "coordinate": [10, 20] }))
        .await;
    stopper.join().unwrap();
    fixture
        .wait_for_input(|seen| button(seen) == [true, false])
        .await;

    // Stopped between left_mouse_down and left_mouse_up.
    fixture.agent.set_enabled(true);
    fixture.ok_text("left_mouse_down", json!({})).await;
    fixture.agent.set_enabled(false);
    fixture
        .wait_for_input(|seen| button(seen) == [true, false])
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn several_windows_without_a_connection_ask_for_one() {
    let folders = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let endpoints = folders
        .iter()
        .map(|folder| {
            control::serve_at(
                &tokio::runtime::Handle::current(),
                Agent::new(),
                test_endpoint(folder.path()),
            )
            .unwrap()
        })
        .collect();
    let (client_io, server_io) = tokio::io::duplex(1 << 16);
    let bridge = Bridge::for_endpoints(ScreenshotLimits::default(), endpoints);
    tokio::spawn(async move {
        let running = bridge.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    for arguments in [json!({}), json!({ "session": "Work PC" })] {
        let result = client
            .call_tool(
                CallToolRequestParams::new("screenshot")
                    .with_arguments(arguments.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("not connected"),
            "{result}"
        );
    }
}
