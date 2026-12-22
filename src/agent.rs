//! What the agent can do with the open connection. Requests arrive from `rdpilot-mcp` through
//! the control socket and run one at a time, in order.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine as _;
use ironrdp_pdu::input::fast_path::FastPathInputEvent;

use crate::clipboard::{ClipboardHub, PASTE_SETTLE};
use crate::control::protocol::{Button, Point, Request, Response, ScrollDirection};
use crate::input::{self, MouseButton, WHEEL_NOTCH};
use crate::keymap::{Combination, Layout, Modifiers, Scancode, keystrokes, sc};
use crate::screenshot::{self, CursorImage, ScreenshotLimits, ScreenshotSpace};
use crate::session::{Pointer, Session, Status};

/// The screen counts as settled after this long without updates.
const SETTLE_IDLE: Duration = Duration::from_millis(300);
/// Screenshots wait at most this long for the screen to settle.
const SETTLE_MAX: Duration = Duration::from_secs(3);
/// Pause between moving the mouse and pressing, so hover effects can follow.
const HOVER: Duration = Duration::from_millis(30);
/// Pause between keystrokes, also between the keys of a combination. Windows mishandles keys
/// that arrive together: consoles and the Run dialog's autocompletion drop, repeat or reorder
/// characters, and the second of two modifiers can come after the click it was meant for.
const KEYSTROKE_GAP: Duration = Duration::from_millis(20);
/// How long a click holds the button, and the pause between the clicks of a double-click. Windows
/// ignores a right-click on the desktop when both arrive in one packet.
const CLICK_HOLD: Duration = Duration::from_millis(50);
/// A held key starts repeating after this long, as Windows' default settings have it.
const REPEAT_DELAY: Duration = Duration::from_millis(500);
/// Pause between the repeats of a held key.
const REPEAT_INTERVAL: Duration = Duration::from_millis(33);
/// How long after an action a copy on the remote computer may take to arrive.
const COPY_DELAY: Duration = Duration::from_secs(1);
/// Longest `wait` and `hold_key`.
const MAX_WAIT: f64 = 300.0;
/// How often a long wait checks whether the user stopped the agent.
const STOP_CHECK: Duration = Duration::from_millis(200);

/// Why an action stopped early.
enum Stop {
    Paused,
    Closed,
}

impl Stop {
    fn response(self) -> Response {
        match self {
            Self::Paused => Response::error(PAUSED),
            Self::Closed => Response::error("The remote desktop connection closed."),
        }
    }
}

const PAUSED: &str =
    "The user paused the agent in RDPilot. Ask the user to switch the agent back on.";

pub const NOT_CONNECTED: &str =
    "RDPilot is running but not connected to a remote desktop. Ask the user to connect.";

/// The agent's side of the app, shared by the UI and the control socket.
pub struct Agent {
    enabled: AtomicBool,
    busy: AtomicBool,
    /// `left_mouse_down` holds the left button until `left_mouse_up`.
    holding: AtomicBool,
    /// Changes whenever the user stops the agent, so running actions notice.
    generation: AtomicU64,
    last_action: Mutex<Option<Instant>>,
    session: Mutex<Option<Arc<Session>>>,
    queue: tokio::sync::Mutex<()>,
    repaint: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Default for Agent {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            busy: AtomicBool::new(false),
            holding: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            last_action: Mutex::new(None),
            session: Mutex::new(None),
            queue: tokio::sync::Mutex::new(()),
            repaint: Mutex::new(None),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Marks the agent as sending input while alive; the human's input is ignored meanwhile.
struct Busy<'a>(&'a Agent);

impl<'a> Busy<'a> {
    fn new(agent: &'a Agent) -> Self {
        agent.busy.store(true, Ordering::SeqCst);
        agent.repaint();
        Self(agent)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        *lock(&self.0.last_action) = Some(Instant::now());
        self.0.busy.store(false, Ordering::SeqCst);
        self.0.repaint();
    }
}

impl Agent {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The connection the agent works on.
    pub fn set_session(&self, session: Option<Arc<Session>>) {
        *lock(&self.session) = session;
    }

    pub fn session(&self) -> Option<Arc<Session>> {
        lock(&self.session).clone()
    }

    /// Called whenever the agent's activity changes, so the UI can show it.
    pub fn set_repaint(&self, repaint: impl Fn() + Send + Sync + 'static) {
        *lock(&self.repaint) = Some(Box::new(repaint));
    }

    fn repaint(&self) {
        if let Some(repaint) = lock(&self.repaint).as_ref() {
            repaint();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Switches the agent on or off; switching off stops what it is doing.
    pub fn set_enabled(&self, enabled: bool) {
        if !enabled {
            self.generation.fetch_add(1, Ordering::SeqCst);
            // The "agent is in control" frame goes away at once.
            *lock(&self.last_action) = None;
            if self.holding.swap(false, Ordering::SeqCst)
                && let Some(session) = self.session()
            {
                let (x, y) = session.state().pointer_position.unwrap_or_default();
                session.try_send(vec![input::mouse_button(MouseButton::Left, false, x, y)]);
            }
        }
        self.enabled.store(enabled, Ordering::SeqCst);
        self.repaint();
    }

    /// Whether the agent is sending input right now.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Whether the agent is enabled and acted within `within`.
    pub fn active_within(&self, within: Duration) -> bool {
        self.is_enabled()
            && (self.is_busy() || lock(&self.last_action).is_some_and(|at| at.elapsed() < within))
    }

    fn last_action(&self) -> Instant {
        lock(&self.last_action).unwrap_or_else(Instant::now)
    }

    fn check(&self, generation: u64) -> Result<(), Stop> {
        if self.is_enabled() && self.generation.load(Ordering::SeqCst) == generation {
            Ok(())
        } else {
            Err(Stop::Paused)
        }
    }

    /// Runs one request.
    pub async fn handle(&self, request: Request) -> Response {
        if let Request::Hello = request {
            return Response::Hello {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                session: self
                    .session()
                    .map(|session| session.profile.display_name().to_owned()),
            };
        }
        let _turn = self.queue.lock().await;
        let Some(session) = self.session() else {
            return Response::error(NOT_CONNECTED);
        };
        if let Request::Status { limits } = &request {
            return Response::text(self.status(&session, limits));
        }
        if !self.is_enabled() {
            return Response::error(PAUSED);
        }
        match session.status() {
            Status::Connected => {}
            Status::Connecting | Status::Reconnecting { .. } => {
                return Response::error(
                    "The remote desktop is still connecting. Wait a moment and try again.",
                );
            }
            other => {
                return Response::error(format!(
                    "The remote desktop is not connected ({other:?})."
                ));
            }
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let result = self.run(&session, request, generation).await;
        match result {
            Ok(response) => response,
            Err(stop) => {
                // Nothing may stay pressed after an interrupted action.
                session.try_send(release_all());
                stop.response()
            }
        }
    }

    async fn run(
        &self,
        session: &Session,
        request: Request,
        generation: u64,
    ) -> Result<Response, Stop> {
        let layout = Layout::from_lcid(session.profile.keyboard_layout).0;
        Ok(match request {
            Request::Hello | Request::Status { .. } => unreachable!("handled before"),
            Request::Screenshot { limits } => self.screenshot(session, &limits, None).await,
            Request::Zoom { limits, region } => {
                self.screenshot(session, &limits, Some(region)).await
            }
            Request::Click {
                limits,
                coordinate,
                button,
                count,
                modifiers,
            } => {
                let modifiers = match parse_modifiers(modifiers.as_deref()) {
                    Ok(modifiers) => modifiers,
                    Err(response) => return Ok(response),
                };
                let (x, y) = target(session, &limits, coordinate);
                let button = match button {
                    Button::Left => MouseButton::Left,
                    Button::Right => MouseButton::Right,
                    Button::Middle => MouseButton::Middle,
                };
                let _busy = Busy::new(self);
                self.send(session, generation, release_all()).await?;
                self.press_modifiers(session, generation, modifiers, true)
                    .await?;
                self.move_to(session, generation, x, y).await?;
                tokio::time::sleep(HOVER).await;
                for click in 0..count.clamp(1, 3) {
                    if click > 0 {
                        tokio::time::sleep(CLICK_HOLD).await;
                    }
                    self.send(
                        session,
                        generation,
                        vec![input::mouse_button(button, true, x, y)],
                    )
                    .await?;
                    tokio::time::sleep(CLICK_HOLD).await;
                    // Also when the user stopped the agent meanwhile: the button must not stay down.
                    let release = vec![input::mouse_button(button, false, x, y)];
                    if !session.send(release).await {
                        return Err(Stop::Closed);
                    }
                }
                self.press_modifiers(session, generation, modifiers, false)
                    .await?;
                Response::text("OK")
            }
            Request::Drag {
                limits,
                start,
                end,
                modifiers,
            } => {
                let modifiers = match parse_modifiers(modifiers.as_deref()) {
                    Ok(modifiers) => modifiers,
                    Err(response) => return Ok(response),
                };
                let space = space(session, &limits);
                let from = space.to_desktop(start[0], start[1]);
                let to = space.to_desktop(end[0], end[1]);
                let _busy = Busy::new(self);
                self.send(session, generation, release_all()).await?;
                self.press_modifiers(session, generation, modifiers, true)
                    .await?;
                let (fx, fy) = (from.0 as u16, from.1 as u16);
                self.move_to(session, generation, fx, fy).await?;
                tokio::time::sleep(HOVER).await;
                self.send(
                    session,
                    generation,
                    vec![input::mouse_button(MouseButton::Left, true, fx, fy)],
                )
                .await?;
                let dragged: Result<(), Stop> = async {
                    const STEPS: u32 = 12;
                    for step in 1..=STEPS {
                        let x = lerp(from.0, to.0, step, STEPS);
                        let y = lerp(from.1, to.1, step, STEPS);
                        tokio::time::sleep(Duration::from_millis(15)).await;
                        self.move_to(session, generation, x, y).await?;
                    }
                    let (tx, ty) = (to.0 as u16, to.1 as u16);
                    self.send(
                        session,
                        generation,
                        vec![input::mouse_button(MouseButton::Left, false, tx, ty)],
                    )
                    .await?;
                    self.press_modifiers(session, generation, modifiers, false)
                        .await
                }
                .await;
                if let Err(stop) = dragged {
                    let (x, y) = session.state().pointer_position.unwrap_or((fx, fy));
                    session.try_send(vec![input::mouse_button(MouseButton::Left, false, x, y)]);
                    return Err(stop);
                }
                Response::text("OK")
            }
            Request::MouseMove { limits, coordinate } => {
                let (x, y) = target(session, &limits, Some(coordinate));
                let _busy = Busy::new(self);
                self.move_to(session, generation, x, y).await?;
                Response::text("OK")
            }
            Request::LeftButton { pressed } => {
                let (x, y) = session.state().pointer_position.unwrap_or_default();
                let _busy = Busy::new(self);
                if pressed {
                    // Before the press, so that stopping the agent right after it releases it too.
                    self.holding.store(true, Ordering::SeqCst);
                }
                self.send(
                    session,
                    generation,
                    vec![input::mouse_button(MouseButton::Left, pressed, x, y)],
                )
                .await?;
                if !pressed {
                    self.holding.store(false, Ordering::SeqCst);
                }
                Response::text("OK")
            }
            Request::CursorPosition { limits } => {
                let (x, y) = session.state().pointer_position.unwrap_or_default();
                let (sx, sy) = space(session, &limits).from_desktop(u32::from(x), u32::from(y));
                Response::text(format!("X={sx}, Y={sy}"))
            }
            Request::Scroll {
                limits,
                coordinate,
                direction,
                amount,
                modifiers,
            } => {
                let modifiers = match parse_modifiers(modifiers.as_deref()) {
                    Ok(modifiers) => modifiers,
                    Err(response) => return Ok(response),
                };
                let (x, y) = target(session, &limits, coordinate);
                let notches = amount.clamp(1, 100) as i32;
                let (units, horizontal) = match direction {
                    ScrollDirection::Up => (notches * WHEEL_NOTCH, false),
                    ScrollDirection::Down => (-notches * WHEEL_NOTCH, false),
                    ScrollDirection::Left => (-notches * WHEEL_NOTCH, true),
                    ScrollDirection::Right => (notches * WHEEL_NOTCH, true),
                };
                let _busy = Busy::new(self);
                self.send(session, generation, release_all()).await?;
                self.press_modifiers(session, generation, modifiers, true)
                    .await?;
                self.move_to(session, generation, x, y).await?;
                self.send(session, generation, input::wheel(units, horizontal, x, y))
                    .await?;
                self.press_modifiers(session, generation, modifiers, false)
                    .await?;
                Response::text("OK")
            }
            Request::Type { text } => {
                let _busy = Busy::new(self);
                self.send(session, generation, release_all()).await?;
                self.type_text(session, generation, &text).await?;
                Response::text("OK")
            }
            Request::Key { text, repeat } => {
                let combination = match Combination::parse(&text, layout) {
                    Ok(combination) => combination,
                    Err(error) => return Ok(Response::error(error.to_string())),
                };
                let _busy = Busy::new(self);
                self.send(session, generation, release_all()).await?;
                let (main, modifiers) = combination.split();
                for _ in 0..repeat.clamp(1, 100) {
                    self.keys(session, generation, modifiers, true).await?;
                    // In one go, so that stopping the agent never leaves the key pressed.
                    self.send(session, generation, main.tap_events()).await?;
                    self.keys(session, generation, modifiers, false).await?;
                    tokio::time::sleep(KEYSTROKE_GAP).await;
                }
                Response::text("OK")
            }
            Request::HoldKey { text, seconds } => {
                let combination = match Combination::parse(&text, layout) {
                    Ok(combination) => combination,
                    Err(error) => return Ok(Response::error(error.to_string())),
                };
                let _busy = Busy::new(self);
                self.send(session, generation, release_all()).await?;
                let (main, modifiers) = combination.split();
                self.keys(session, generation, modifiers, true).await?;
                self.send(session, generation, main.events(true)).await?;
                let held = self
                    .hold(session, generation, main, wait_time(seconds))
                    .await;
                session.try_send(main.events(false));
                held?;
                self.keys(session, generation, modifiers, false).await?;
                Response::text("OK")
            }
            Request::Wait { seconds } => {
                self.sleep(generation, wait_time(seconds)).await?;
                Response::text("OK")
            }
            Request::ClipboardRead => match &session.clipboard {
                Some(clipboard) => {
                    self.await_remote_copy(clipboard, generation).await?;
                    match clipboard.read().await {
                        Ok(text) => Response::text(text),
                        Err(error) => Response::error(error.to_string()),
                    }
                }
                None => Response::error("Clipboard redirection is off."),
            },
            Request::ClipboardWrite { text } => match &session.clipboard {
                Some(clipboard) => {
                    // A paste the last action started has to fetch the old text first.
                    let last = *lock(&self.last_action);
                    if let Some(at) = last {
                        tokio::time::sleep(PASTE_SETTLE.saturating_sub(at.elapsed())).await;
                    }
                    match clipboard.write(text).await {
                        Ok(()) => Response::text("OK"),
                        Err(error) => Response::error(error.to_string()),
                    }
                }
                None => Response::error("Clipboard redirection is off."),
            },
        })
    }

    /// Types `text` one keystroke at a time.
    async fn type_text(&self, session: &Session, generation: u64, text: &str) -> Result<(), Stop> {
        for keystroke in keystrokes(text) {
            self.send(session, generation, keystroke).await?;
            tokio::time::sleep(KEYSTROKE_GAP).await;
        }
        Ok(())
    }

    /// Gives a copy that the last action made on the remote computer time to arrive, so a read
    /// right after `ctrl+c` gets the new text instead of the old.
    async fn await_remote_copy(
        &self,
        clipboard: &ClipboardHub,
        generation: u64,
    ) -> Result<(), Stop> {
        let Some(last) = *lock(&self.last_action) else {
            return Ok(());
        };
        let deadline = last + COPY_DELAY;
        let mut changes = clipboard.subscribe_remote_changes();
        while !clipboard.remote_changed_since(last) {
            self.check(generation)?;
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let slice = (deadline - now).min(STOP_CHECK);
            if let Ok(Err(_)) = tokio::time::timeout(slice, changes.changed()).await {
                return Err(Stop::Closed);
            }
        }
        Ok(())
    }

    async fn send(
        &self,
        session: &Session,
        generation: u64,
        events: Vec<FastPathInputEvent>,
    ) -> Result<(), Stop> {
        self.check(generation)?;
        if session.send(events).await {
            Ok(())
        } else {
            Err(Stop::Closed)
        }
    }

    async fn move_to(
        &self,
        session: &Session,
        generation: u64,
        x: u16,
        y: u16,
    ) -> Result<(), Stop> {
        self.send(session, generation, vec![input::mouse_move(x, y)])
            .await?;
        session.set_pointer_position(x, y);
        Ok(())
    }

    async fn press_modifiers(
        &self,
        session: &Session,
        generation: u64,
        modifiers: Modifiers,
        pressed: bool,
    ) -> Result<(), Stop> {
        self.keys(session, generation, &modifiers.press_order(), pressed)
            .await
    }

    /// Presses `keys` one after the other, or releases them in reverse, with a pause between
    /// them and whatever they are held for.
    async fn keys(
        &self,
        session: &Session,
        generation: u64,
        keys: &[Scancode],
        pressed: bool,
    ) -> Result<(), Stop> {
        if pressed {
            for key in keys {
                self.send(session, generation, key.events(true)).await?;
                tokio::time::sleep(KEYSTROKE_GAP).await;
            }
        } else {
            for key in keys.iter().rev() {
                tokio::time::sleep(KEYSTROKE_GAP).await;
                self.send(session, generation, key.events(false)).await?;
            }
        }
        Ok(())
    }

    /// Keeps the pressed `key` down for `time`, repeating it like a keyboard does.
    async fn hold(
        &self,
        session: &Session,
        generation: u64,
        key: Scancode,
        time: Duration,
    ) -> Result<(), Stop> {
        if key.is_modifier() {
            return self.sleep(generation, time).await;
        }
        let deadline = Instant::now() + time;
        self.sleep(generation, time.min(REPEAT_DELAY)).await?;
        while Instant::now() < deadline {
            self.send(session, generation, key.events(true)).await?;
            let left = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(left.min(REPEAT_INTERVAL)).await;
        }
        self.check(generation)
    }

    /// Sleeps for `time`, stopping early when the user stops the agent.
    async fn sleep(&self, generation: u64, time: Duration) -> Result<(), Stop> {
        let deadline = Instant::now() + time;
        while Instant::now() < deadline {
            self.check(generation)?;
            tokio::time::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50)),
            )
            .await;
        }
        self.check(generation)
    }

    async fn screenshot(
        &self,
        session: &Session,
        limits: &ScreenshotLimits,
        region: Option<[i64; 4]>,
    ) -> Response {
        session
            .framebuffer
            .wait_settled(self.last_action(), SETTLE_IDLE, SETTLE_MAX)
            .await;
        let space = space(session, limits);
        let desktop_region = match region {
            Some(region) => match space.region_to_desktop(region) {
                Some(rect) => Some(rect),
                None => return Response::error("The region lies outside the screen."),
            },
            None => None,
        };
        let cursor = cursor(session);
        // Only the copy happens under the lock; scaling and encoding would stall the screen.
        let capture = screenshot::Capture::take(&session.framebuffer.lock(), desktop_region);
        let rendered = match capture {
            Ok(capture) => {
                let (width, height, upscale) = (space.width, space.height, region.is_some());
                tokio::task::spawn_blocking(move || {
                    screenshot::render(
                        capture,
                        cursor.as_ref().map(|(image, x, y)| (image, *x, *y)),
                        width,
                        height,
                        upscale,
                    )
                })
                .await
                .unwrap_or_else(|error| Err(screenshot::ScreenshotError::Failed(error.to_string())))
            }
            Err(error) => Err(error),
        };
        match rendered {
            Ok(shot) => {
                let note = match region {
                    None => format!(
                        "Screenshot of the remote Windows desktop, {}×{} pixels. Coordinates refer to this image.",
                        shot.width, shot.height
                    ),
                    Some([x0, y0, x1, y1]) => format!(
                        "Zoomed view of [{x0}, {y0}, {x1}, {y1}], {}×{} pixels. Keep using full-screenshot coordinates for actions.",
                        shot.width, shot.height
                    ),
                };
                Response::Image {
                    png_base64: base64::engine::general_purpose::STANDARD.encode(&shot.png),
                    width: shot.width,
                    height: shot.height,
                    note,
                }
            }
            Err(error) => Response::error(error.to_string()),
        }
    }

    fn status(&self, session: &Session, limits: &ScreenshotLimits) -> String {
        let profile = &session.profile;
        let space = space(session, limits);
        let user = match profile.domain.trim() {
            "" => profile.username.clone(),
            domain => format!("{domain}\\{}", profile.username),
        };
        let (layout, known) = Layout::from_lcid(profile.keyboard_layout);
        let layout = if known {
            format!("{layout:?} (0x{:04X})", profile.keyboard_layout)
        } else {
            format!(
                "unknown (0x{:04X}); key names use the US layout",
                profile.keyboard_layout
            )
        };
        let folder = match &session.shared_folder {
            Some(folder) => format!(
                "Shared folder: {} on this computer is {} on the remote computer, if the server allows drive redirection.",
                folder.display(),
                crate::drive::REMOTE_PATH
            ),
            None => "Shared folder: off.".to_owned(),
        };
        let clipboard = match &session.clipboard {
            Some(clipboard) if clipboard.is_ready() => "ready",
            Some(_) => "not available (the server may block clipboard redirection)",
            None => "off",
        };
        format!(
            "Connection \"{}\" to {} as {user}: {:?}.\n\
             Remote desktop {}×{} pixels; screenshots are {}×{} and all coordinates refer to screenshot pixels.\n\
             Agent control: {}. Clipboard: {clipboard}.\n\
             Keyboard layout set for this connection: {layout}. If Windows uses another input language, `key` can press the wrong letter or symbol; `type` is not affected.\n\
             {folder}",
            profile.display_name(),
            profile.endpoint(),
            session.status(),
            space.desktop_width,
            space.desktop_height,
            space.width,
            space.height,
            if self.is_enabled() {
                "on"
            } else {
                "paused by the user"
            },
        )
    }
}

fn space(session: &Session, limits: &ScreenshotLimits) -> ScreenshotSpace {
    let fb = session.framebuffer.lock();
    ScreenshotSpace::new(fb.width(), fb.height(), limits)
}

/// Desktop pixel for a screenshot coordinate, or where the cursor is.
fn target(session: &Session, limits: &ScreenshotLimits, coordinate: Option<Point>) -> (u16, u16) {
    match coordinate {
        Some([x, y]) => {
            let (x, y) = space(session, limits).to_desktop(x, y);
            (x as u16, y as u16)
        }
        None => session.state().pointer_position.unwrap_or_default(),
    }
}

fn lerp(from: u32, to: u32, step: u32, steps: u32) -> u16 {
    let value =
        f64::from(from) + (f64::from(to) - f64::from(from)) * f64::from(step) / f64::from(steps);
    value.round() as u16
}

/// The time an agent asked to wait or hold a key for.
fn wait_time(seconds: f64) -> Duration {
    if seconds.is_finite() {
        Duration::from_secs_f64(seconds.clamp(0.0, MAX_WAIT))
    } else {
        Duration::ZERO
    }
}

fn parse_modifiers(text: Option<&str>) -> Result<Modifiers, Response> {
    match text {
        None => Ok(Modifiers::default()),
        Some(text) => Modifiers::parse(text).map_err(|error| Response::error(error.to_string())),
    }
}

/// Releases every modifier, whoever pressed it; releasing a key that is up does nothing.
fn release_all() -> Vec<FastPathInputEvent> {
    sc::MODIFIERS
        .into_iter()
        .flat_map(|key| key.events(false))
        .collect()
}

/// The cursor to draw into screenshots and where it is.
fn cursor(session: &Session) -> Option<(CursorImage, u32, u32)> {
    let state = session.state();
    let (x, y) = state.pointer_position?;
    let image = match &state.pointer {
        Pointer::Hidden => return None,
        Pointer::Default => default_arrow(),
        Pointer::Bitmap(bitmap) => CursorImage {
            width: u32::from(bitmap.width),
            height: u32::from(bitmap.height),
            hotspot_x: u32::from(bitmap.hotspot_x),
            hotspot_y: u32::from(bitmap.hotspot_y),
            rgba: bitmap.bitmap_data.clone(),
        },
    };
    Some((image, u32::from(x), u32::from(y)))
}

/// A plain arrow for when the server shows the system's default cursor.
fn default_arrow() -> CursorImage {
    const ARROW: [&str; 19] = [
        "X...........",
        "XX..........",
        "XoX.........",
        "XooX........",
        "XoooX.......",
        "XooooX......",
        "XoooooX.....",
        "XooooooX....",
        "XoooooooX...",
        "XooooooooX..",
        "XoooooXXXXX.",
        "XooXooX.....",
        "XoX.XooX....",
        "XX..XooX....",
        "X....XooX...",
        ".....XooX...",
        "......XooX..",
        "......XooX..",
        ".......XX...",
    ];
    let rgba = ARROW
        .iter()
        .flat_map(|row| row.chars())
        .flat_map(|pixel| match pixel {
            'X' => [0, 0, 0, 255],
            'o' => [255, 255, 255, 255],
            _ => [0, 0, 0, 0],
        })
        .collect();
    CursorImage {
        width: 12,
        height: 19,
        hotspot_x: 0,
        hotspot_y: 0,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_is_complete() {
        let arrow = default_arrow();
        assert_eq!(arrow.rgba.len(), 12 * 19 * 4);
    }

    #[test]
    fn interpolation_reaches_the_end() {
        assert_eq!(lerp(0, 100, 0, 12), 0);
        assert_eq!(lerp(0, 100, 12, 12), 100);
        assert_eq!(lerp(100, 0, 6, 12), 50);
    }

    #[test]
    fn waits_are_limited() {
        assert_eq!(wait_time(1.5), Duration::from_millis(1500));
        assert_eq!(wait_time(1e9), Duration::from_secs(300));
        assert_eq!(wait_time(-1.0), Duration::ZERO);
        assert_eq!(wait_time(f64::NAN), Duration::ZERO);
    }

    #[test]
    fn release_covers_both_sides() {
        assert_eq!(release_all().len(), 8);
    }

    #[tokio::test]
    async fn without_a_session_the_agent_explains_what_to_do() {
        let agent = Agent::new();
        let response = agent
            .handle(Request::Screenshot {
                limits: ScreenshotLimits::default(),
            })
            .await;
        let Response::Error { message } = response else {
            panic!("expected an error");
        };
        assert!(message.contains("not connected"));
    }
}
