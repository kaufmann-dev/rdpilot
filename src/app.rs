//! The window: saved connections, the connection dialogs, and the remote desktop itself.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::RenderState;
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Event, FontId, Frame, Key, KeyboardShortcut,
    Layout, Margin, Modifiers, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions,
    UiBuilder, Vec2, ViewportCommand, pos2, vec2,
};
use ironrdp_pdu::input::fast_path::FastPathInputEvent;

use crate::agent::Agent;
use crate::clipboard::NativeClipboard;
use crate::control::{self, endpoint::Endpoint};
use crate::display::{DesktopLayout, MAX_SIDE, MIN_SIDE, ResizeDebouncer, snap_to_pixel};
use crate::drive;
use crate::input::{self, HeldKeys, MouseButton, WheelAccumulator};
use crate::keymap::{Combination, Layout as KeyboardLayout, sc};
use crate::mcp::parse_size;
use crate::profile::{Profile, Security, Store, format_fingerprint};
use crate::render::DesktopTexture;
use crate::screenshot::ScreenshotLimits;
use crate::session::{ClipboardMode, Pointer, Session, SessionConfig, Status};
use crate::theme;
use crate::ui::{self, Button, Icon, Kind, RowAction, Severity};

/// Keyboard layouts offered in the connection form.
const LAYOUTS: [(u32, &str); 4] = [
    (0x0407, "German (Germany)"),
    (0x0C07, "German (Austria)"),
    (0x0807, "German (Switzerland)"),
    (0x0409, "English (US)"),
];

/// Opens the form for a new connection.
const NEW_CONNECTION: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);

/// Height of the strip at the top edge that reveals the toolbar.
const TOOLBAR_REVEAL: f32 = 6.0;
/// Toolbar width assumed before it was first drawn.
const TOOLBAR_WIDTH: f32 = 460.0;
/// The agent's frame stays this long after its last action.
const AGENT_SHOWN_FOR: Duration = Duration::from_millis(1500);
/// How long a copy button shows that it copied.
const COPIED_FOR: f64 = 2.0;

/// Width of the cards on the empty start screen and over the desktop.
const CARD_WIDTH: f32 = 456.0;

/// The copy buttons, to show which one just copied.
const COPY_COMMAND: u8 = 0;
const COPY_CONFIG: u8 = 1;
const COPY_FINGERPRINT: u8 = 2;
const COPY_PINNED: u8 = 3;

pub struct App {
    runtime: tokio::runtime::Handle,
    agent: Arc<Agent>,
    /// Where `rdpilot-mcp` reaches this app, or why it cannot.
    control: Result<Endpoint, String>,
    show_agent_setup: bool,
    render_state: RenderState,
    store: Option<Store>,
    profiles: Vec<Profile>,
    notice: Option<String>,
    editor: Option<Editor>,
    prompt: Option<PasswordPrompt>,
    /// The connection (by id) whose deletion waits for confirmation.
    confirm_delete: Option<String>,
    /// Which copy button copied, and when (in egui time).
    copied: Option<(u8, f64)>,
    active: Option<ActiveSession>,
}

struct Editor {
    profile: Profile,
    server: String,
    /// The fixed desktop size as typed, `WxH`.
    size: String,
    password: String,
    is_new: bool,
    has_saved_password: bool,
    error: Option<String>,
}

struct PasswordPrompt {
    profile: Profile,
    password: String,
    remember: bool,
    /// The password field got the focus once; after that, Tab may move it.
    focused: bool,
}

/// Where the desktop was drawn in the last frame.
#[derive(Clone, Copy, Debug)]
struct Surface {
    rect: Rect,
    desktop_width: u32,
    desktop_height: u32,
}

impl Surface {
    /// Desktop pixel under a window position, if it is on the desktop.
    fn desktop_position(&self, pos: Pos2) -> Option<(u16, u16)> {
        self.rect.contains(pos).then(|| self.clamped(pos))
    }

    fn clamped(&self, pos: Pos2) -> (u16, u16) {
        let x = (pos.x - self.rect.min.x) / self.rect.width() * self.desktop_width as f32;
        let y = (pos.y - self.rect.min.y) / self.rect.height() * self.desktop_height as f32;
        let x = (x.floor().max(0.0) as u32).min(self.desktop_width.saturating_sub(1));
        let y = (y.floor().max(0.0) as u32).min(self.desktop_height.saturating_sub(1));
        (x as u16, y as u16)
    }

    /// Window points per desktop pixel.
    fn scale(&self) -> f32 {
        self.rect.width() / self.desktop_width.max(1) as f32
    }
}

struct PointerSprite {
    version: u64,
    texture: TextureHandle,
    size: Vec2,
    hotspot: Vec2,
}

struct ActiveSession {
    session: Arc<Session>,
    /// The system clipboard; it belongs to this thread.
    clipboard: Option<NativeClipboard>,
    password: String,
    texture: DesktopTexture,
    debouncer: ResizeDebouncer,
    keys: HeldKeys,
    buttons: Vec<MouseButton>,
    wheel: WheelAccumulator,
    pointer: Option<PointerSprite>,
    surface: Option<Surface>,
    /// The toolbar while it is shown.
    toolbar: Option<Rect>,
    /// Width of the toolbar when it was last shown; the strip that reveals it is as wide.
    toolbar_width: f32,
    /// Bars and chips over the desktop; input there is not forwarded.
    overlays: Vec<Rect>,
    fullscreen: bool,
    last_mouse: Option<(u16, u16)>,
}

impl ActiveSession {
    fn release_everything(&mut self) -> Vec<FastPathInputEvent> {
        let mut events = self.keys.release_all();
        let (x, y) = self.last_mouse.unwrap_or_default();
        for button in self.buttons.drain(..) {
            events.push(input::mouse_button(button, false, x, y));
        }
        events
    }

    fn send_combination(&self, text: &str) {
        let layout = KeyboardLayout::from_lcid(self.session.profile.keyboard_layout).0;
        if let Ok(combination) = Combination::parse(text, layout) {
            self.session.try_send(combination.tap_events());
        }
    }
}

/// What the user chose over the desktop, applied after it is drawn.
enum Action {
    TrustCertificate {
        always: bool,
        endpoint: String,
        fingerprint: String,
    },
    Reconnect,
    EditConnection,
    CloseSession,
    ShowAgentSetup,
}

impl App {
    /// `store` holds the saved connections; `None` keeps them in memory only.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        runtime: tokio::runtime::Handle,
        store: Option<Store>,
    ) -> Result<Self, String> {
        theme::apply(&cc.egui_ctx);
        let agent = Agent::new();
        let repaint_ctx = cc.egui_ctx.clone();
        agent.set_repaint(move || repaint_ctx.request_repaint());
        let control =
            control::serve(&runtime, Arc::clone(&agent)).map_err(|error| error.to_string());
        let render_state = cc
            .wgpu_render_state
            .clone()
            .ok_or("the graphics driver did not provide a wgpu device")?;
        let (profiles, notice) = match store.as_ref().map(Store::profiles) {
            Some(Ok(profiles)) => (profiles, None),
            Some(Err(error)) => (Vec::new(), Some(error.to_string())),
            None => (
                Vec::new(),
                Some("No configuration folder; connections cannot be saved.".to_owned()),
            ),
        };
        Ok(Self {
            runtime,
            agent,
            control,
            show_agent_setup: false,
            render_state,
            store,
            profiles,
            notice,
            editor: None,
            prompt: None,
            confirm_delete: None,
            copied: None,
            active: None,
        })
    }

    /// The open connection, if any.
    pub fn session(&self) -> Option<&Arc<Session>> {
        self.active.as_ref().map(|active| &active.session)
    }

    fn modal_open(&self) -> bool {
        self.editor.is_some()
            || self.prompt.is_some()
            || self.show_agent_setup
            || self.confirm_delete.is_some()
    }

    /// Changes the connections, in the saved file too.
    fn update_profiles(&mut self, change: impl Fn(&mut Vec<Profile>)) {
        match self
            .store
            .as_ref()
            .map(|store| store.update_profiles(&change))
        {
            Some(Ok(profiles)) => self.profiles = profiles,
            Some(Err(error)) => {
                self.notice = Some(error.to_string());
                change(&mut self.profiles);
            }
            None => change(&mut self.profiles),
        }
    }

    /// Connects right away with a saved password, or asks for one.
    fn request_connect(&mut self, ctx: &egui::Context, profile: Profile) {
        match profile
            .remember_password
            .then(|| profile.load_password())
            .flatten()
        {
            Some(password) => {
                let accepted = self.pinned(&profile);
                self.connect(ctx, profile, password, accepted);
            }
            None => {
                let remember = profile.remember_password;
                self.prompt = Some(PasswordPrompt {
                    profile,
                    password: String::new(),
                    remember,
                    focused: false,
                });
            }
        }
    }

    fn pinned(&self, profile: &Profile) -> Option<String> {
        self.store.as_ref()?.pinned_certificate(&profile.endpoint())
    }

    fn connect(
        &mut self,
        ctx: &egui::Context,
        profile: Profile,
        password: String,
        accepted: Option<String>,
    ) {
        // Reconnecting keeps the window as it is.
        let fullscreen = self.active.as_ref().is_some_and(|active| active.fullscreen);
        if let Some(active) = self.active.take() {
            self.close(active);
        }
        let ppp = ctx.pixels_per_point();
        let layout = wanted_layout(&profile, ctx.content_rect().size() * ppp, ppp);
        let repaint_ctx = ctx.clone();
        let shared_folder = if profile.share_folder {
            match drive::folder_for(&profile) {
                Ok(folder) => Some(folder),
                Err(error) => {
                    self.notice = Some(format!("The shared folder is not available: {error}"));
                    None
                }
            }
        } else {
            None
        };
        let (session, clipboard) = Session::start(
            &self.runtime,
            SessionConfig {
                profile: profile.clone(),
                password: password.clone(),
                layout,
                accepted_certificate: accepted,
                clipboard: ClipboardMode::System,
                shared_folder,
            },
            move || repaint_ctx.request_repaint(),
        );
        self.agent.set_session(Some(Arc::clone(&session)));
        let mut debouncer = ResizeDebouncer::default();
        debouncer.connected(layout);
        ctx.send_viewport_cmd(ViewportCommand::Title(format!(
            "RDPilot — {}",
            profile.display_name()
        )));
        self.active = Some(ActiveSession {
            session,
            clipboard,
            password,
            texture: DesktopTexture::default(),
            debouncer,
            keys: HeldKeys::default(),
            buttons: Vec::new(),
            wheel: WheelAccumulator::default(),
            pointer: None,
            surface: None,
            toolbar: None,
            toolbar_width: TOOLBAR_WIDTH,
            overlays: Vec::new(),
            fullscreen,
            last_mouse: None,
        });
    }

    fn close(&mut self, mut active: ActiveSession) {
        self.agent.set_session(None);
        let release = active.release_everything();
        active.session.try_send(release);
        active.session.disconnect();
        active.texture.free(&self.render_state);
    }

    /// Ends the session and returns to the start screen.
    fn end_session(&mut self, ctx: &egui::Context) -> Option<Profile> {
        let active = self.active.take()?;
        if active.fullscreen {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
        let profile = active.session.profile.clone();
        self.close(active);
        ctx.send_viewport_cmd(ViewportCommand::Title("RDPilot".into()));
        Some(profile)
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::TrustCertificate {
                always,
                endpoint,
                fingerprint,
            } => {
                if always
                    && let Some(store) = &self.store
                    && let Err(error) = store.pin_certificate(&endpoint, &fingerprint)
                {
                    self.notice = Some(error.to_string());
                }
                if let Some(active) = &self.active {
                    let profile = active.session.profile.clone();
                    let password = active.password.clone();
                    self.connect(ctx, profile, password, Some(fingerprint));
                }
            }
            Action::Reconnect => {
                if let Some(active) = &self.active {
                    let profile = active.session.profile.clone();
                    let password = active.password.clone();
                    let accepted = self.pinned(&profile);
                    self.connect(ctx, profile, password, accepted);
                }
            }
            Action::EditConnection => {
                if let Some(profile) = self.end_session(ctx) {
                    let saved = self
                        .profiles
                        .iter()
                        .find(|saved| saved.id == profile.id)
                        .cloned()
                        .unwrap_or(profile);
                    self.editor = Some(Editor::new(saved, false));
                }
            }
            Action::ShowAgentSetup => self.show_agent_setup = true,
            Action::CloseSession => {
                self.end_session(ctx);
            }
        }
    }

    /// Whether copy button `id` copied a moment ago; keeps repainting until that ends.
    fn just_copied(&self, ctx: &egui::Context, id: u8) -> bool {
        just_copied(self.copied, ctx, id)
    }

    // ── Start screen ──────────────────────────────────────────────────────────────────────

    fn start_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let new_shortcut = ctx.format_shortcut(&NEW_CONNECTION);

        egui::Panel::top("toolbar")
            .frame(
                Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(Margin::symmetric(10, 7)),
            )
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (mark, _) = ui.allocate_exact_size(vec2(24.0, 28.0), Sense::hover());
                    ui::paint_icon(
                        ui.painter(),
                        Rect::from_center_size(mark.center(), vec2(22.0, 22.0)),
                        Icon::BrandMark,
                        theme::TEXT,
                    );
                    if Button::new("New connection…", Kind::Secondary)
                        .icon(Icon::Plus)
                        .show(ui)
                        .on_hover_text(format!("Add a remote computer ({new_shortcut})"))
                        .clicked()
                    {
                        self.editor = Some(Editor::new(Profile::default(), true));
                    }
                    if Button::new("Connect agent…", Kind::Secondary)
                        .icon(Icon::Agent)
                        .show(ui)
                        .on_hover_text("Let an AI agent use the remote desktop")
                        .clicked()
                    {
                        self.show_agent_setup = true;
                    }
                });
            });

        egui::Panel::bottom("status")
            .frame(
                Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(Margin::symmetric(10, 4)),
            )
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        match &self.control {
                            Ok(_) => ui::status_pill(ui, Severity::Success, "Agent ready")
                                .on_hover_text(
                                    "An AI agent can reach RDPilot once you connect it.",
                                ),
                            Err(error) => ui::status_pill(
                                ui,
                                Severity::Error,
                                &format!("The agent cannot reach RDPilot: {error}"),
                            ),
                        };
                        if let Some(notice) = self.notice.clone() {
                            if ui::sized_icon_button(
                                ui,
                                Icon::Close,
                                "Dismiss",
                                false,
                                "Dismiss",
                                20.0,
                            )
                            .clicked()
                            {
                                self.notice = None;
                            }
                            ui::status_pill(ui, Severity::Warning, &notice);
                        }
                        let hint = if self.profiles.is_empty() {
                            format!(
                                "Remote Desktop for AI agents  ·  {new_shortcut}: new connection"
                            )
                        } else {
                            format!(
                                "Click a connection to connect  ·  {new_shortcut}: new connection"
                            )
                        };
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(hint).size(11.5).color(theme::MUTED),
                                )
                                .truncate(),
                            );
                        });
                    });
                });
            });

        let mut chosen = None;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::BACKGROUND))
            .show(ui, |ui| {
                if self.profiles.is_empty() {
                    self.empty_state(ui, &new_shortcut);
                    return;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        let width = (ui.available_width() - 48.0).clamp(280.0, 740.0);
                        let margin = ((ui.available_width() - width) * 0.5).max(16.0);
                        ui.add_space(24.0);
                        ui.horizontal(|ui| {
                            ui.add_space(margin);
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                let count = match self.profiles.len() {
                                    1 => "1 saved".to_owned(),
                                    n => format!("{n} saved"),
                                };
                                ui::panel_header(ui, "CONNECTIONS", &count);
                                ui.add_space(theme::SPACING);
                                ui.spacing_mut().item_spacing.y = 6.0;
                                for (index, profile) in self.profiles.iter().enumerate() {
                                    if let Some(action) = ui::connection_row(
                                        ui,
                                        profile.display_name(),
                                        &connection_detail(profile),
                                        profile.security.label(),
                                    ) {
                                        chosen = Some((index, action));
                                    }
                                }
                                ui.add_space(24.0);
                            });
                        });
                    });
            });

        match chosen {
            Some((index, RowAction::Connect)) => {
                let profile = self.profiles[index].clone();
                self.request_connect(&ctx, profile);
            }
            Some((index, RowAction::Edit)) => {
                self.editor = Some(Editor::new(self.profiles[index].clone(), false));
            }
            Some((index, RowAction::Delete)) => {
                self.confirm_delete = Some(self.profiles[index].id.clone());
            }
            None => {}
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, new_shortcut: &str) {
        let area = ui.max_rect();
        let size = vec2(CARD_WIDTH.min(area.width() - 32.0), 300.0);
        let card = Align2::CENTER_CENTER.align_size_within_rect(size, area);
        ui.scope_builder(UiBuilder::new().max_rect(card), |ui| {
            ui::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    let (mark, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                    ui::paint_icon(ui.painter(), mark, Icon::BrandMark, theme::TEXT);
                    ui.add_space(10.0);
                    ui.label(RichText::new("No connections yet").size(17.0));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Add the computer you want to reach over Remote Desktop.")
                            .size(12.0)
                            .color(theme::MUTED),
                    );
                    ui.add_space(14.0);
                    if Button::new("New connection…", Kind::Primary)
                        .icon(Icon::Plus)
                        .shortcut(new_shortcut)
                        .show(ui)
                        .clicked()
                    {
                        self.editor = Some(Editor::new(Profile::default(), true));
                    }
                    ui.add_space(14.0);
                    ui::hairline(ui);
                    ui.add_space(12.0);
                    if ui::card_link(
                        ui,
                        Icon::Agent,
                        "Let an AI agent use the remote desktop",
                        "Register RDPilot as an MCP server once",
                    )
                    .clicked()
                    {
                        self.show_agent_setup = true;
                    }
                });
            });
        });
    }

    // ── Dialogs ───────────────────────────────────────────────────────────────────────────

    fn editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let title = if editor.is_new {
            "New connection"
        } else {
            "Edit connection"
        };
        let buttons = [
            Button::new("Cancel", Kind::Secondary),
            Button::new("Save", Kind::Primary),
        ];
        let response = ui::modal(ctx, "editor", title, 460.0, &buttons, |ui| {
            let grid = |id: &str| {
                egui::Grid::new(id)
                    .num_columns(2)
                    .min_col_width(92.0)
                    .spacing(vec2(theme::SPACING_LG, theme::SPACING))
            };
            let field =
                |ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str, password: bool| {
                    let label = ui.label(RichText::new(label).color(theme::TEXT_SECONDARY));
                    let edit = ui
                        .add(
                            egui::TextEdit::singleline(text)
                                .hint_text(hint)
                                .password(password)
                                .desired_width(290.0),
                        )
                        .labelled_by(label.id);
                    ui.end_row();
                    edit.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
                };

            let mut enter = false;
            ui::section_label(ui, "SERVER");
            grid("editor_server").show(ui, |ui| {
                enter |= field(ui, "Name", &mut editor.profile.name, "Work PC", false);
                enter |= field(
                    ui,
                    "Server",
                    &mut editor.server,
                    "pc.example.com or pc:3389",
                    false,
                );
            });
            ui.add_space(theme::SPACING_LG);

            ui::section_label(ui, "SIGN-IN");
            grid("editor_sign_in").show(ui, |ui| {
                enter |= field(ui, "Domain", &mut editor.profile.domain, "optional", false);
                enter |= field(ui, "User name", &mut editor.profile.username, "", false);
                let hint = if editor.has_saved_password {
                    "unchanged"
                } else {
                    ""
                };
                enter |= field(ui, "Password", &mut editor.password, hint, true);
                ui.label("");
                ui::checkbox(
                    ui,
                    &mut editor.profile.remember_password,
                    "Remember password in the system keychain",
                );
                ui.end_row();
            });
            ui.add_space(theme::SPACING_LG);

            ui::section_label(ui, "SESSION");
            grid("editor_session").show(ui, |ui| {
                ui.label(RichText::new("Security").color(theme::TEXT_SECONDARY));
                ui.allocate_ui(vec2(290.0, 28.0), |ui| {
                    ui::segmented_toggle(
                        ui,
                        &mut editor.profile.security,
                        &[
                            (
                                Security::Nla,
                                "NLA",
                                "Network Level Authentication: you sign in before the desktop opens",
                            ),
                            (
                                Security::Tls,
                                "TLS",
                                "Without Network Level Authentication: you sign in at the Windows logon screen",
                            ),
                        ],
                    );
                });
                ui.end_row();
                if editor.profile.security == Security::Tls {
                    ui.label("");
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "For servers without Network Level Authentication; you sign in at the Windows logon screen.",
                            )
                            .size(11.5)
                            .color(theme::MUTED),
                        )
                        .wrap(),
                    );
                    ui.end_row();
                }
                let keyboard = ui.label(RichText::new("Keyboard").color(theme::TEXT_SECONDARY));
                let current = LAYOUTS
                    .iter()
                    .find(|(id, _)| *id == editor.profile.keyboard_layout)
                    .map_or_else(
                        || format!("0x{:04X}", editor.profile.keyboard_layout),
                        |(_, name)| (*name).to_owned(),
                    );
                egui::ComboBox::from_id_salt("layout")
                    .selected_text(current)
                    .width(290.0)
                    .show_ui(ui, |ui| {
                        for (id, name) in LAYOUTS {
                            ui.selectable_value(&mut editor.profile.keyboard_layout, id, name);
                        }
                    })
                    .response
                    .labelled_by(keyboard.id);
                ui.end_row();
                ui.label("");
                ui::checkbox(
                    ui,
                    &mut editor.profile.share_folder,
                    &format!("Share a folder as {}", drive::REMOTE_PATH),
                );
                ui.end_row();
                let desktop_size =
                    ui.label(RichText::new("Desktop size").color(theme::TEXT_SECONDARY));
                ui.allocate_ui(vec2(290.0, 28.0), |ui| {
                    ui::segmented_toggle(
                        ui,
                        &mut editor.profile.fixed_size,
                        &[
                            (
                                false,
                                "Window",
                                "The remote desktop follows the window size and your display scaling",
                            ),
                            (
                                true,
                                "Fixed",
                                "The remote desktop keeps one size at 100 %, so agent screenshots need no scaling",
                            ),
                        ],
                    );
                });
                ui.end_row();
                if editor.profile.fixed_size {
                    ui.label("");
                    let edit = ui
                        .add(
                            egui::TextEdit::singleline(&mut editor.size)
                                .hint_text("1920x1080")
                                .desired_width(290.0),
                        )
                        .labelled_by(desktop_size.id);
                    enter |= edit.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                    ui.end_row();
                    if let Some((text, color)) = fixed_size_hint(&editor.size) {
                        ui.label("");
                        ui.add(
                            egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap(),
                        );
                        ui.end_row();
                    }
                }
            });

            if let Some(error) = &editor.error {
                ui.add_space(theme::SPACING);
                ui::error_box(ui, error);
            }
            enter
        });
        match response.clicked {
            Some(1) => {}
            Some(_) => {
                self.editor = None;
                return;
            }
            None if response.inner => {}
            None if response.dismissed => {
                self.editor = None;
                return;
            }
            None => return,
        }
        match editor.apply_server().and_then(|()| editor.apply_size()) {
            Ok(()) => {
                let editor = self.editor.take().expect("editor is open");
                self.store_editor(editor);
            }
            Err(error) => editor.error = Some(error),
        }
    }

    fn store_editor(&mut self, editor: Editor) {
        let profile = editor.profile;
        if !profile.remember_password {
            profile.forget_password();
        } else if !editor.password.is_empty()
            && let Err(error) = profile.save_password(&editor.password)
        {
            self.notice = Some(format!("The password could not be saved: {error}"));
        }
        self.update_profiles(
            |profiles| match profiles.iter_mut().find(|p| p.id == profile.id) {
                Some(existing) => *existing = profile.clone(),
                None => profiles.push(profile.clone()),
            },
        );
    }

    fn password_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let title = format!("Connect to {}", prompt.profile.display_name());
        let buttons = [
            Button::new("Cancel", Kind::Secondary),
            Button::new("Connect", Kind::Primary),
        ];
        let response = ui::modal(ctx, "password", &title, 380.0, &buttons, |ui| {
            let label = ui.label(RichText::new("Password").color(theme::TEXT_SECONDARY));
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut prompt.password)
                        .password(true)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            if !prompt.focused {
                field.request_focus();
                prompt.focused = true;
            }
            let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            ui::checkbox(ui, &mut prompt.remember, "Remember password");
            enter
        });
        match response.clicked {
            Some(1) => {}
            Some(_) => {
                self.prompt = None;
                return;
            }
            None if response.inner => {}
            None if response.dismissed => {
                self.prompt = None;
                return;
            }
            None => return,
        }
        let prompt = self.prompt.take().expect("prompt is open");
        let mut profile = prompt.profile;
        if prompt.remember != profile.remember_password {
            profile.remember_password = prompt.remember;
            self.update_profiles(|profiles| {
                if let Some(existing) = profiles.iter_mut().find(|p| p.id == profile.id) {
                    existing.remember_password = prompt.remember;
                }
            });
        }
        if prompt.remember
            && let Err(error) = profile.save_password(&prompt.password)
        {
            self.notice = Some(format!("The password could not be saved: {error}"));
        }
        let accepted = self.pinned(&profile);
        self.connect(ctx, profile, prompt.password, accepted);
    }

    fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete.clone() else {
            return;
        };
        let Some(index) = self.profiles.iter().position(|profile| profile.id == id) else {
            self.confirm_delete = None;
            return;
        };
        let title = format!("Delete {}?", self.profiles[index].display_name());
        let buttons = [
            Button::new("Cancel", Kind::Secondary),
            Button::new("Delete", Kind::Danger).icon(Icon::Trash),
        ];
        let response = ui::modal(ctx, "delete", &title, 380.0, &buttons, |ui| {
            ui.label(
                RichText::new("Its saved password is removed from the keychain too.")
                    .color(theme::TEXT_SECONDARY),
            );
        });
        match response.clicked {
            Some(1) => {
                self.confirm_delete = None;
                self.profiles[index].forget_password();
                self.update_profiles(|profiles| profiles.retain(|profile| profile.id != id));
            }
            Some(_) => self.confirm_delete = None,
            None if response.dismissed => self.confirm_delete = None,
            None => {}
        }
    }

    fn agent_setup_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_agent_setup {
            return;
        }
        let bridge = bridge_path();
        // An AppImage runs from a folder that exists only while it is open.
        let temporary = std::env::var_os("APPDIR").is_some_and(|dir| bridge.starts_with(dir));
        let command = bridge.display().to_string();
        let config = serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": { "rdpilot": { "command": command } }
        }))
        .unwrap_or_default();
        let copied = [
            self.just_copied(ctx, COPY_COMMAND),
            self.just_copied(ctx, COPY_CONFIG),
        ];
        let time = ctx.input(|input| input.time);
        let control = self.control.as_ref().map_err(Clone::clone);
        let buttons = [Button::new("Done", Kind::Primary)];
        let response = ui::modal(
            ctx,
            "agent_setup",
            "Connect an agent",
            580.0,
            &buttons,
            |ui| {
                ui.add(
                egui::Label::new(
                    RichText::new(
                        "Register RDPilot in your AI agent once, as a local (stdio) MCP server. While a connection is \
                         open here, the agent can then see and control the remote desktop. Nothing is installed on \
                         the remote computer.",
                    )
                    .color(theme::TEXT_SECONDARY),
                )
                .wrap(),
            );
                ui.add_space(theme::SPACING);
                match &control {
                    Ok(_) => {
                        ui::status_pill(ui, Severity::Success, "RDPilot is ready for the agent.")
                    }
                    Err(error) => ui::status_pill(
                        ui,
                        Severity::Error,
                        &format!("The agent cannot reach RDPilot: {error}"),
                    ),
                };
                if temporary {
                    ui.add_space(theme::SPACING);
                    let warning = "The path below changes whenever the AppImage starts. Install the .deb or .rpm \
                                   package to let an agent control RDPilot.";
                    ui.add(
                        egui::Label::new(RichText::new(warning).color(theme::WARNING).size(12.5))
                            .wrap(),
                    );
                }
                ui.add_space(theme::SPACING_LG);
                let mut copy = None;
                ui.label(RichText::new("Server command").size(12.5).strong());
                if ui::copy_box(ui, &command, copied[0]) {
                    copy = Some(COPY_COMMAND);
                }
                ui.add_space(theme::SPACING);
                ui.label(
                    RichText::new("JSON configuration (mcpServers)")
                        .size(12.5)
                        .strong(),
                );
                if ui::copy_box(ui, &config, copied[1]) {
                    copy = Some(COPY_CONFIG);
                }
                ui.add_space(theme::SPACING);
                ui.add(
                egui::Label::new(
                    RichText::new(
                        "A blue frame shows while the agent acts. Your mouse and keyboard pause meanwhile; Stop agent ends it at once.",
                    )
                    .color(theme::MUTED)
                    .size(11.5),
                )
                .wrap(),
            );
                copy
            },
        );
        if let Some(id) = response.inner {
            self.copied = Some((id, time));
        }
        if response.clicked.is_some() || response.dismissed {
            self.show_agent_setup = false;
        }
    }

    // ── Session view ──────────────────────────────────────────────────────────────────────

    fn session_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let ctx = ui.ctx().clone();
        let render_state = self.render_state.clone();
        let agent = Arc::clone(&self.agent);
        let time = ctx.input(|input| input.time);
        let copied = [
            just_copied(self.copied, &ctx, COPY_FINGERPRINT),
            just_copied(self.copied, &ctx, COPY_PINNED),
        ];
        let active = self.active.as_mut()?;
        let status = active.session.status();
        let ppp = ctx.pixels_per_point();
        let mut action = None;
        let mut copy = None;
        active.overlays.clear();

        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::CANVAS))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let fixed = active.session.profile.fixed_size;
                let wanted = wanted_layout(&active.session.profile, area.size() * ppp, ppp);
                if status.is_connected() {
                    let restored = active.session.state().restored_size.take();
                    if restored.is_some_and(|size| size != (wanted.width, wanted.height)) {
                        // Send the window's size again.
                        active.debouncer = ResizeDebouncer::default();
                    }
                    if let Some(layout) = active.debouncer.update(wanted, Instant::now()) {
                        active.session.resize(layout);
                    }
                    if active.debouncer.is_pending() {
                        ctx.request_repaint_after(Duration::from_millis(50));
                    }
                }

                let (desktop_width, desktop_height) = {
                    let fb = active.session.framebuffer.lock();
                    (fb.width(), fb.height())
                };
                active.surface = None;
                if desktop_width > 0 && desktop_height > 0 {
                    let desktop = vec2(desktop_width as f32, desktop_height as f32);
                    let (size, fits) = picture_size(desktop, area.size(), ppp, fixed);
                    let min = area.center() - size / 2.0;
                    let min = pos2(snap_to_pixel(min.x, ppp), snap_to_pixel(min.y, ppp));
                    let rect = Rect::from_min_size(min, size);
                    let filter = if is_whole(size.x * ppp / desktop.x) {
                        wgpu::FilterMode::Nearest
                    } else {
                        wgpu::FilterMode::Linear
                    };
                    if let Some((id, _, _)) =
                        active
                            .texture
                            .sync(&render_state, &active.session.framebuffer, filter)
                    {
                        ui.painter().image(
                            id,
                            rect,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    let surface = Surface {
                        rect,
                        desktop_width,
                        desktop_height,
                    };
                    active.surface = Some(surface);
                    if !fits && status.is_connected() {
                        ui::overlay_chip(
                            ui.painter(),
                            area.right_bottom() - vec2(12.0, 12.0),
                            Align2::RIGHT_BOTTOM,
                            "scaled",
                        );
                    }
                    draw_pointer(ui, &ctx, active, surface, ppp);
                }
                if agent.active_within(AGENT_SHOWN_FOR) {
                    ui.painter().rect_stroke(
                        area.shrink(1.0),
                        CornerRadius::ZERO,
                        Stroke::new(2.0, theme::AGENT),
                        egui::StrokeKind::Inside,
                    );
                    ctx.request_repaint_after(AGENT_SHOWN_FOR);
                }
                if !status.is_connected() {
                    ui.painter().rect_filled(area, 0.0, theme::OVERLAY_BG);
                    (action, copy) = status_card(&ctx, &status, &active.session.profile, copied);
                }
            });

        if let Some(id) = copy {
            self.copied = Some((id, time));
        }
        let active = self.active.as_mut()?;
        if action.is_none() && status.is_connected() {
            action = toolbar(&ctx, active, &agent);
            if let Some(rect) = agent_overlay(&ctx, &agent) {
                active.overlays.push(rect);
            }
        } else {
            active.toolbar = None;
        }
        if let Some(notice) = self.notice.clone() {
            let (rect, dismissed) = notice_chip(&ctx, &notice);
            active.overlays.push(rect);
            if dismissed {
                self.notice = None;
            }
        }
        action
    }
}

impl Editor {
    fn new(profile: Profile, is_new: bool) -> Self {
        let server = if profile.port == 3389 || profile.host.is_empty() {
            profile.host.clone()
        } else {
            profile.endpoint()
        };
        let has_saved_password =
            !is_new && profile.remember_password && profile.load_password().is_some();
        let [width, height] = profile.desktop_size;
        Self {
            profile,
            server,
            size: format!("{width}x{height}"),
            password: String::new(),
            is_new,
            has_saved_password,
            error: None,
        }
    }

    /// Splits `host[:port]` into the profile.
    fn apply_server(&mut self) -> Result<(), String> {
        let server = self.server.trim();
        if server.is_empty() {
            return Err("Enter the server's name or address.".into());
        }
        let (host, port) = match server.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
                let port = port
                    .parse::<u16>()
                    .map_err(|_| format!("`{port}` is not a port number."))?;
                (host.trim_matches(['[', ']']).to_owned(), port)
            }
            _ => (server.trim_matches(['[', ']']).to_owned(), 3389),
        };
        self.profile.host = host;
        self.profile.port = port;
        if self.profile.name.trim().is_empty() {
            self.profile.name = self.profile.host.clone();
        }
        Ok(())
    }

    /// Checks the fixed desktop size, if it is on, and stores it in the profile.
    fn apply_size(&mut self) -> Result<(), String> {
        if !self.profile.fixed_size {
            return Ok(());
        }
        let (width, height) = parse_fixed_size(&self.size)?;
        self.profile.desktop_size = [width, height];
        Ok(())
    }
}

/// A typed `WxH` desktop size within what Display Control accepts, its width made even.
fn parse_fixed_size(text: &str) -> Result<(u16, u16), String> {
    let (width, height) = parse_size(text.trim())?;
    let range = MIN_SIDE..=MAX_SIDE;
    if !range.contains(&width) || !range.contains(&height) {
        return Err(format!(
            "The desktop size must be between {MIN_SIDE} and {MAX_SIDE} pixels on each side."
        ));
    }
    let side = |value: u32| u16::try_from(value).unwrap_or(u16::MAX);
    Ok((side(width & !1), side(height)))
}

/// What a fixed desktop size means for the agent's screenshots: a note when they show it as it
/// is, a warning when they scale it down. Nothing while the size does not parse.
fn fixed_size_hint(text: &str) -> Option<(String, Color32)> {
    let (width, height) = parse_fixed_size(text).ok()?;
    let (width, height) = (u32::from(width), u32::from(height));
    let limits = ScreenshotLimits::default();
    let default = format!("{}x{}", limits.max_long, limits.max_short);
    let (shown_width, shown_height) = limits.fit(width, height);
    Some(if (shown_width, shown_height) == (width, height) {
        (
            format!(
                "Windows runs at 100 %. Agent screenshots show every pixel as it is \
                 (rdpilot-mcp's default limit is {default})."
            ),
            theme::MUTED,
        )
    } else {
        (
            format!(
                "Larger than rdpilot-mcp's screenshots ({default} by default): the agent sees \
                 it scaled down to {shown_width}x{shown_height}."
            ),
            theme::WARNING,
        )
    })
}

/// The remote desktop layout for a connection in a window of `physical` device pixels.
fn wanted_layout(profile: &Profile, physical: Vec2, ppp: f32) -> DesktopLayout {
    if profile.fixed_size {
        let [width, height] = profile.desktop_size;
        DesktopLayout::fixed(u32::from(width), u32::from(height))
    } else {
        DesktopLayout::for_window(physical.x.round() as u32, physical.y.round() as u32, ppp)
    }
}

/// The size in points to draw a desktop of `desktop` pixels at in `area`, and whether it fits
/// without shrinking. A desktop that follows the window is shown 1:1 in device pixels, which is
/// the normal case; it is shrunk only while a new size is on its way. A fixed desktop shows one
/// remote pixel per point, as large as the display scaling, and shrinks when the window is
/// smaller.
fn picture_size(desktop: Vec2, area: Vec2, ppp: f32, fixed: bool) -> (Vec2, bool) {
    let natural = if fixed { desktop } else { desktop / ppp };
    let fits = natural.x <= area.x + 0.5 && natural.y <= area.y + 0.5;
    if fits {
        (natural, true)
    } else {
        (
            natural * (area.x / natural.x).min(area.y / natural.y),
            false,
        )
    }
}

/// Whether device pixels per remote pixel is a whole number, so the picture stays sharp
/// without filtering.
fn is_whole(factor: f32) -> bool {
    factor >= 1.0 - 1e-3 && (factor - factor.round()).abs() < 1e-3
}

fn just_copied(copied: Option<(u8, f64)>, ctx: &egui::Context, id: u8) -> bool {
    let now = ctx.input(|input| input.time);
    let recent = copied.is_some_and(|(which, at)| which == id && now - at < COPIED_FOR);
    if recent {
        ctx.request_repaint_after(Duration::from_millis(250));
    }
    recent
}

/// `host:port · DOMAIN\user` for the connection list.
fn connection_detail(profile: &Profile) -> String {
    let user = match (profile.domain.trim(), profile.username.trim()) {
        ("", user) => user.to_owned(),
        (domain, user) => format!("{domain}\\{user}"),
    };
    if user.is_empty() {
        profile.endpoint()
    } else {
        format!("{}  ·  {user}", profile.endpoint())
    }
}

fn draw_pointer(
    ui: &egui::Ui,
    ctx: &egui::Context,
    active: &mut ActiveSession,
    surface: Surface,
    ppp: f32,
) {
    // Only on the desktop itself: bars, chips and dialogs keep the normal cursor.
    let Some(pos) = ctx.pointer_hover_pos().filter(|pos| {
        surface.rect.contains(*pos)
            && ctx
                .layer_id_at(*pos)
                .is_none_or(|layer| layer.order == egui::Order::Background)
    }) else {
        return;
    };
    let (pointer, version) = {
        let state = active.session.state();
        (state.pointer.clone(), state.pointer_version)
    };
    match pointer {
        Pointer::Default => ctx.set_cursor_icon(CursorIcon::Default),
        Pointer::Hidden => ctx.set_cursor_icon(CursorIcon::None),
        Pointer::Bitmap(bitmap) => {
            ctx.set_cursor_icon(CursorIcon::None);
            if active
                .pointer
                .as_ref()
                .is_none_or(|sprite| sprite.version != version)
            {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [usize::from(bitmap.width), usize::from(bitmap.height)],
                    &bitmap.bitmap_data,
                );
                active.pointer = Some(PointerSprite {
                    version,
                    texture: ctx.load_texture("remote-pointer", image, TextureOptions::NEAREST),
                    size: vec2(f32::from(bitmap.width), f32::from(bitmap.height)),
                    hotspot: vec2(f32::from(bitmap.hotspot_x), f32::from(bitmap.hotspot_y)),
                });
            }
            if let Some(sprite) = &active.pointer {
                let scale = surface.scale();
                let min = pos - sprite.hotspot * scale;
                let min = pos2(snap_to_pixel(min.x, ppp), snap_to_pixel(min.y, ppp));
                let rect = Rect::from_min_size(min, sprite.size * scale);
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("pointer"),
                ));
                painter.image(
                    sprite.texture.id(),
                    rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }
    }
}

/// The card over the desktop while it is not connected. Returns what the user chose and which
/// copy button copied.
fn status_card(
    ctx: &egui::Context,
    status: &Status,
    profile: &Profile,
    copied: [bool; 2],
) -> (Option<Action>, Option<u8>) {
    let mut action = None;
    let mut copy = None;
    let width = CARD_WIDTH.min(ctx.content_rect().width() - 32.0);
    let name = profile.display_name();
    egui::Area::new(egui::Id::unique("status_card"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui::card_frame().show(ui, |ui| {
                ui.set_width(width - 56.0);
                ui.vertical_centered(|ui| {
                    let lead = |ui: &mut egui::Ui, icon: Icon, color: Color32| {
                        let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                        ui::paint_icon(ui.painter(), rect, icon, color);
                        ui.add_space(10.0);
                    };
                    let title = |ui: &mut egui::Ui, text: &str, color: Color32| {
                        ui.label(RichText::new(text).size(16.0).color(color));
                        ui.add_space(4.0);
                    };
                    let muted = |ui: &mut egui::Ui, text: &str| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(text).size(12.0).color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    };
                    match status {
                        Status::Connected => {}
                        Status::Connecting => {
                            lead(ui, Icon::BrandMark, theme::TEXT);
                            title(ui, &format!("Connecting to {name}…"), theme::TEXT);
                            muted(ui, &profile.endpoint());
                            ui.add_space(12.0);
                            ui.add(egui::Spinner::new().size(16.0).color(theme::MUTED));
                            ui.add_space(14.0);
                            if ui::button_row(
                                ui,
                                Align::Center,
                                &[Button::new("Cancel", Kind::Secondary)],
                            )
                            .is_some()
                            {
                                action = Some(Action::CloseSession);
                            }
                        }
                        Status::Reconnecting { attempt, maximum } => {
                            lead(ui, Icon::BrandMark, theme::TEXT);
                            title(ui, "Connection lost", theme::TEXT);
                            muted(
                                ui,
                                &format!("Reconnecting to {name}, attempt {attempt} of {maximum}…"),
                            );
                            ui.add_space(12.0);
                            ui::progress_bar(
                                ui,
                                200.0,
                                *attempt as f32 / (*maximum).max(1) as f32,
                            );
                            ui.add_space(14.0);
                            if ui::button_row(
                                ui,
                                Align::Center,
                                &[Button::new("Disconnect", Kind::Secondary)],
                            )
                            .is_some()
                            {
                                action = Some(Action::CloseSession);
                            }
                        }
                        Status::UntrustedCertificate {
                            endpoint,
                            fingerprint,
                            pinned: None,
                        } => {
                            lead(ui, Icon::Shield, theme::TEXT_SECONDARY);
                            title(ui, "Unknown server certificate", theme::TEXT);
                            muted(
                                ui,
                                &format!(
                                    "The identity of {endpoint} cannot be verified. Compare the fingerprint with the one shown on the server before trusting it."
                                ),
                            );
                            ui.add_space(12.0);
                            if ui::copy_box(ui, &format_fingerprint(fingerprint), copied[0]) {
                                copy = Some(COPY_FINGERPRINT);
                            }
                            ui.add_space(14.0);
                            let trust = |always| Action::TrustCertificate {
                                always,
                                endpoint: endpoint.clone(),
                                fingerprint: fingerprint.clone(),
                            };
                            match ui::button_row(
                                ui,
                                Align::Center,
                                &[
                                    Button::new("Cancel", Kind::Secondary),
                                    Button::new("Trust once", Kind::Secondary),
                                    Button::new("Always trust", Kind::Primary),
                                ],
                            ) {
                                Some(0) => action = Some(Action::CloseSession),
                                Some(1) => action = Some(trust(false)),
                                Some(_) => action = Some(trust(true)),
                                None => {}
                            }
                        }
                        Status::UntrustedCertificate {
                            endpoint,
                            fingerprint,
                            pinned: Some(pinned),
                        } => {
                            lead(ui, Icon::WarningTriangle, theme::ERROR);
                            title(ui, "Server certificate changed", theme::ERROR);
                            muted(
                                ui,
                                &format!(
                                    "{endpoint} shows a different certificate than the one you trusted. Servers renew certificates, but this can also mean that someone intercepts the connection. Continue only if you know why it changed."
                                ),
                            );
                            ui.add_space(12.0);
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui::section_label(ui, "TRUSTED BEFORE");
                                if ui::copy_box(ui, &format_fingerprint(pinned), copied[1]) {
                                    copy = Some(COPY_PINNED);
                                }
                                ui.add_space(theme::SPACING_SM);
                                ui::section_label(ui, "NOW");
                                if ui::copy_box(ui, &format_fingerprint(fingerprint), copied[0]) {
                                    copy = Some(COPY_FINGERPRINT);
                                }
                            });
                            ui.add_space(14.0);
                            match ui::button_row(
                                ui,
                                Align::Center,
                                &[
                                    Button::new("Trust new certificate", Kind::Danger),
                                    Button::new("Cancel", Kind::Primary),
                                ],
                            ) {
                                Some(0) => {
                                    action = Some(Action::TrustCertificate {
                                        always: true,
                                        endpoint: endpoint.clone(),
                                        fingerprint: fingerprint.clone(),
                                    });
                                }
                                Some(_) => action = Some(Action::CloseSession),
                                None => {}
                            }
                        }
                        Status::Failed(message) => {
                            lead(ui, Icon::AlertCircle, theme::ERROR);
                            title(ui, "Connection failed", theme::TEXT);
                            ui.add_space(4.0);
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui::error_box(ui, message);
                            });
                            ui.add_space(14.0);
                            match ui::button_row(
                                ui,
                                Align::Center,
                                &[
                                    Button::new("Close", Kind::Secondary),
                                    Button::new("Edit connection", Kind::Secondary)
                                        .icon(Icon::Pencil),
                                    Button::new("Try again", Kind::Primary),
                                ],
                            ) {
                                Some(0) => action = Some(Action::CloseSession),
                                Some(1) => action = Some(Action::EditConnection),
                                Some(_) => action = Some(Action::Reconnect),
                                None => {}
                            }
                        }
                        Status::Disconnected(reason) => {
                            lead(ui, Icon::Monitor, theme::MUTED);
                            title(ui, "Disconnected", theme::TEXT);
                            muted(
                                ui,
                                reason
                                    .as_deref()
                                    .unwrap_or("The connection to the remote computer ended."),
                            );
                            ui.add_space(14.0);
                            match ui::button_row(
                                ui,
                                Align::Center,
                                &[
                                    Button::new("Close", Kind::Secondary),
                                    Button::new("Reconnect", Kind::Primary),
                                ],
                            ) {
                                Some(0) => action = Some(Action::CloseSession),
                                Some(_) => action = Some(Action::Reconnect),
                                None => {}
                            }
                        }
                    }
                });
            });
        });
    (action, copy)
}

/// The toolbar at the top edge, shown while the mouse is at the handle or on the bar.
fn toolbar(ctx: &egui::Context, active: &mut ActiveSession, agent: &Agent) -> Option<Action> {
    let content = ctx.content_rect();
    let hover = ctx.pointer_hover_pos();
    // Only the strip above the bar reveals it, so the remote's own top edge stays usable.
    let half = active.toolbar_width * 0.5 + 24.0;
    let near_top = hover.is_some_and(|pos| {
        pos.y <= content.top() + TOOLBAR_REVEAL && (pos.x - content.center().x).abs() <= half
    });
    let over_bar = hover
        .zip(active.toolbar)
        .is_some_and(|(pos, bar)| bar.expand(8.0).contains(pos));
    if !near_top && !over_bar {
        active.toolbar = None;
        // A handle shows where the toolbar is.
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("toolbar_handle"),
        ));
        painter.rect_filled(
            Rect::from_center_size(
                pos2(content.center().x, content.top() + 3.0),
                vec2(40.0, 4.0),
            ),
            2.0,
            theme::OVERLAY_BORDER,
        );
        return None;
    }
    let mut action = None;
    let response = egui::Area::new(egui::Id::unique("toolbar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, 6.0))
        .show(ctx, |ui| {
            ui::overlay_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.add_space(2.0);
                    ui::dot(ui, theme::SUCCESS);
                    let name = active.session.profile.display_name();
                    let width = ui
                        .painter()
                        .layout_no_wrap(name.to_owned(), FontId::proportional(12.5), theme::TEXT)
                        .size()
                        .x
                        .min(180.0)
                        + 4.0;
                    ui.allocate_ui_with_layout(
                        vec2(width, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(name).size(12.5).strong())
                                    .truncate(),
                            );
                        },
                    );
                    ui::separator(ui);
                    let (icon, label) = if active.fullscreen {
                        (Icon::Restore, "Exit full screen")
                    } else {
                        (Icon::Maximize, "Full screen")
                    };
                    if ui::icon_button(ui, icon, label, false, &format!("{label} (Ctrl+Alt+Enter)"))
                        .clicked()
                    {
                        active.fullscreen = !active.fullscreen;
                        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(active.fullscreen));
                    }
                    if ui::icon_button(
                        ui,
                        Icon::Keyboard,
                        "Ctrl+Alt+Del",
                        false,
                        "Send Ctrl+Alt+Del",
                    )
                    .clicked()
                    {
                        active.send_combination("ctrl+alt+Delete");
                    }
                    if ui::icon_button(ui, Icon::WindowsKey, "Win", false, "Press the Windows key")
                        .clicked()
                    {
                        active.send_combination("super");
                    }
                    if let Some(folder) = &active.session.shared_folder
                        && ui::icon_button(
                            ui,
                            Icon::FolderOpen,
                            "Shared folder",
                            false,
                            &format!(
                                "Shared folder: {} on this computer is {} on the remote one.",
                                folder.display(),
                                drive::REMOTE_PATH
                            ),
                        )
                        .clicked()
                    {
                        drive::reveal(folder);
                    }
                    ui::separator(ui);
                    let clicked = if agent.is_enabled() {
                        ui::icon_button(
                            ui,
                            Icon::Pause,
                            "Stop agent",
                            false,
                            "Stop agent: the agent may control this desktop until you stop it.",
                        )
                    } else {
                        ui::icon_button(
                            ui,
                            Icon::Play,
                            "Allow agent",
                            true,
                            "Allow agent: it is paused and may not control this desktop.",
                        )
                    };
                    if clicked.clicked() {
                        agent.set_enabled(!agent.is_enabled());
                    }
                    if ui::icon_button(ui, Icon::Agent, "Connect agent…", false, "Connect agent…")
                        .clicked()
                    {
                        action = Some(Action::ShowAgentSetup);
                    }
                    ui::separator(ui);
                    if Button::new("Disconnect", Kind::Danger)
                        .icon(Icon::Power)
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::CloseSession);
                    }
                });
            });
        });
    let rect = response.response.rect;
    active.toolbar = Some(rect);
    active.toolbar_width = rect.width();
    active.overlays.push(rect);
    action
}

/// At the bottom: while the agent acts, what happens and how to stop it; while it is paused,
/// how to allow it again.
fn agent_overlay(ctx: &egui::Context, agent: &Agent) -> Option<Rect> {
    let acting = agent.active_within(AGENT_SHOWN_FOR);
    if !acting && agent.is_enabled() {
        return None;
    }
    let frame = if acting {
        ui::overlay_frame().stroke(Stroke::new(1.0, theme::AGENT))
    } else {
        ui::overlay_frame()
    };
    let response = egui::Area::new(egui::Id::unique("agent_bar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -10.0))
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_space(2.0);
                    if acting {
                        ui::dot(ui, theme::AGENT);
                        ui.label(
                            RichText::new("Agent is in control")
                                .size(12.5)
                                .color(theme::AGENT),
                        );
                        if Button::new("Stop agent", Kind::Secondary)
                            .icon(Icon::Pause)
                            .show(ui)
                            .clicked()
                        {
                            agent.set_enabled(false);
                        }
                    } else {
                        ui::dot(ui, theme::WARNING);
                        ui.label(
                            RichText::new("Agent paused")
                                .size(12.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        if Button::new("Allow", Kind::Secondary)
                            .icon(Icon::Play)
                            .show(ui)
                            .on_hover_text("Let the agent control this desktop again")
                            .clicked()
                        {
                            agent.set_enabled(true);
                        }
                    }
                });
            });
        });
    Some(response.response.rect)
}

/// A notice over the desktop, such as a shared folder that is not available. Returns its rect
/// and whether it was dismissed.
fn notice_chip(ctx: &egui::Context, notice: &str) -> (Rect, bool) {
    let mut dismissed = false;
    let response = egui::Area::new(egui::Id::unique("notice"))
        .order(egui::Order::Foreground)
        .anchor(Align2::LEFT_BOTTOM, vec2(10.0, -10.0))
        .show(ctx, |ui| {
            ui::overlay_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui::status_pill(ui, Severity::Warning, notice);
                    dismissed =
                        ui::sized_icon_button(ui, Icon::Close, "Dismiss", false, "Dismiss", 20.0)
                            .clicked();
                });
            });
        });
    (response.response.rect, dismissed)
}

/// Copy, cut and paste for the app's own text fields. The window delivers Ctrl+C, Ctrl+X and
/// Ctrl+V (Cmd on macOS) as plain keys so that they reach the remote computer; while a text
/// field here has the focus, they become copy and cut again. Returns whether a paste was asked
/// for, which the window answers with the clipboard's text.
fn local_clipboard_shortcuts(events: &mut [Event]) -> bool {
    let mut paste = false;
    for event in events {
        if let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
            && modifiers.command_only()
        {
            match key {
                Key::C => *event = Event::Copy,
                Key::X => *event = Event::Cut,
                Key::V => paste = true,
                _ => {}
            }
        }
    }
    paste
}

/// `rdpilot-mcp`, installed next to this program.
fn bridge_path() -> std::path::PathBuf {
    let name = if cfg!(windows) {
        "rdpilot-mcp.exe"
    } else {
        "rdpilot-mcp"
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .unwrap_or_else(|| name.into())
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if ctx.egui_wants_keyboard_input() && local_clipboard_shortcuts(&mut raw_input.events) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
        }
        if self.modal_open() {
            if let Some(active) = self.active.as_mut() {
                let release = active.release_everything();
                if !release.is_empty() {
                    active.session.try_send(release);
                }
            }
            return;
        }
        // While the agent sends input, the human's new input is not forwarded; releases still
        // are, so nothing stays pressed (the toolbar and the agent's stop button keep working).
        let agent_busy = self.agent.is_busy();
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let mut events = Vec::new();
        let mut toggle_fullscreen = false;
        for event in &raw_input.events {
            if let Event::WindowFocused(false) = event {
                events.extend(active.release_everything());
            }
        }
        if !active.session.status().is_connected() {
            active.session.try_send(events);
            return;
        }
        let Some(surface) = active.surface else {
            active.session.try_send(events);
            return;
        };
        let typing_locally = ctx.egui_wants_keyboard_input();
        let overlays = std::mem::take(&mut active.overlays);
        let over_overlay = |pos: Pos2| overlays.iter().any(|rect| rect.contains(pos));

        let us_layout = KeyboardLayout::from_lcid(active.session.profile.keyboard_layout)
            == (KeyboardLayout::UsEnglish, true);
        let mut numpad = (0..raw_input.events.len())
            .map(|index| input::numpad_operator(&raw_input.events, index, us_layout))
            .collect::<Vec<_>>()
            .into_iter();

        raw_input.events.retain(|event| {
            let numpad = numpad.next().flatten();
            match event {
                Event::Key {
                    key,
                    physical_key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    if typing_locally {
                        return true;
                    }
                    if *pressed && *key == Key::Enter && modifiers.ctrl && modifiers.alt {
                        toggle_fullscreen = true;
                        return false;
                    }
                    let main = input::scancode(input::pressed_key(*key, *physical_key));
                    if !*pressed {
                        // Without text, a release does not tell / and - of the numpad from the main
                        // keys, but only the pressed one is held.
                        for (twin, operator) in [
                            (sc::SLASH, sc::NUMPAD_DIVIDE),
                            (sc::MINUS, sc::NUMPAD_SUBTRACT),
                        ] {
                            if main == Some(twin) {
                                events.extend(active.keys.key(operator, false));
                            }
                        }
                    }
                    if let Some(scancode) = numpad.or(main)
                        && (!*pressed || !agent_busy)
                    {
                        events.extend(active.keys.key(scancode, *pressed));
                    }
                    false
                }
                Event::Text(_) | Event::Paste(_) | Event::Copy | Event::Cut | Event::Ime(_) => {
                    if let Some(operator) = numpad.filter(|_| !typing_locally && !agent_busy) {
                        events.extend(operator.tap_events());
                    }
                    typing_locally
                }
                Event::PointerMoved(pos) => {
                    if !agent_busy
                        && !over_overlay(*pos)
                        && let Some((x, y)) = surface.desktop_position(*pos).or_else(|| {
                            // Keep following a drag that leaves the desktop.
                            (!active.buttons.is_empty()).then(|| surface.clamped(*pos))
                        })
                    {
                        events.push(input::mouse_move(x, y));
                        active.last_mouse = Some((x, y));
                        active.session.set_pointer_position(x, y);
                    }
                    true
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let button = MouseButton::from_egui(*button);
                    if *pressed {
                        if agent_busy || over_overlay(*pos) {
                            return true;
                        }
                        let Some((x, y)) = surface.desktop_position(*pos) else {
                            return true;
                        };
                        active.buttons.push(button);
                        active.last_mouse = Some((x, y));
                        events.push(input::mouse_button(button, true, x, y));
                        false
                    } else if let Some(index) =
                        active.buttons.iter().position(|held| *held == button)
                    {
                        active.buttons.remove(index);
                        let (x, y) = surface.clamped(*pos);
                        events.push(input::mouse_button(button, false, x, y));
                        false
                    } else {
                        true
                    }
                }
                Event::MouseWheel { unit, delta, .. } => {
                    if agent_busy {
                        return false;
                    }
                    let Some((x, y)) = active.last_mouse.filter(|_| {
                        ctx.pointer_hover_pos()
                            .is_some_and(|pos| surface.rect.contains(pos) && !over_overlay(pos))
                    }) else {
                        return true;
                    };
                    let (vertical, horizontal) = active.wheel.feed(*unit, *delta);
                    if vertical != 0 {
                        events.extend(input::wheel(vertical, false, x, y));
                    }
                    if horizontal != 0 {
                        events.extend(input::wheel(horizontal, true, x, y));
                    }
                    false
                }
                _ => true,
            }
        });
        active.overlays = overlays;
        if toggle_fullscreen {
            active.fullscreen = !active.fullscreen;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(active.fullscreen));
        }
        if !events.is_empty() {
            active.session.try_send(events);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Here rather than in `ui`, which does not run while the window is minimized.
        if let Some(again) = self
            .active
            .as_mut()
            .and_then(|active| active.clipboard.as_mut())
            .and_then(NativeClipboard::poll)
        {
            ctx.request_repaint_after(again);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.active.is_none()
            && !self.modal_open()
            && ctx.input_mut(|input| input.consume_shortcut(&NEW_CONNECTION))
        {
            self.editor = Some(Editor::new(Profile::default(), true));
        }
        if self.active.is_some() {
            if let Some(action) = self.session_view(ui) {
                self.apply(&ctx, action);
            }
        } else {
            self.start_screen(ui);
        }
        self.editor_dialog(&ctx);
        self.password_dialog(&ctx);
        self.delete_dialog(&ctx);
        self.agent_setup_dialog(&ctx);
    }

    fn on_exit(&mut self) {
        if let Some(active) = self.active.take() {
            self.close(active);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn a_desktop_that_follows_the_window_is_shown_pixel_for_pixel() {
        let desktop = vec2(3840.0, 2160.0);
        let (size, fits) = picture_size(desktop, vec2(1920.0, 1080.0), 2.0, false);
        assert_eq!((size, fits), (vec2(1920.0, 1080.0), true));
        assert!(is_whole(size.x * 2.0 / desktop.x));
        // While a smaller window's size is on its way, the old desktop is shrunk.
        let (size, fits) = picture_size(desktop, vec2(960.0, 540.0), 2.0, false);
        assert_eq!((size, fits), (vec2(960.0, 540.0), false));
        assert!(!is_whole(size.x * 2.0 / desktop.x));
    }

    #[test]
    fn a_fixed_desktop_is_shown_at_the_display_scaling() {
        let desktop = vec2(1920.0, 1080.0);
        let large = vec2(3840.0, 2160.0);
        for ppp in [1.0, 2.0] {
            let (size, fits) = picture_size(desktop, large / ppp, ppp, true);
            assert_eq!((size, fits), (desktop, true));
            assert!(is_whole(size.x * ppp / desktop.x), "sharp at {ppp}");
        }
        // At 175 % it has the size of local apps and is filtered.
        let (size, fits) = picture_size(desktop, large / 1.75, 1.75, true);
        assert_eq!((size, fits), (desktop, true));
        assert!(!is_whole(size.x * 1.75 / desktop.x));
        // A smaller window shrinks it.
        let (size, fits) = picture_size(desktop, vec2(960.0, 1000.0), 1.0, true);
        assert_eq!((size, fits), (vec2(960.0, 540.0), false));
    }

    #[test]
    fn fixed_sizes_are_checked() {
        assert_eq!(parse_fixed_size("1921x1080"), Ok((1920, 1080)));
        assert_eq!(parse_fixed_size(" 1280×800 "), Ok((1280, 800)));
        assert!(parse_fixed_size("150x900").is_err());
        assert!(parse_fixed_size("9000x900").is_err());
        assert!(parse_fixed_size("abc").is_err());

        let mut editor = Editor::new(Profile::default(), true);
        assert_eq!(editor.size, "1920x1080");
        editor.size = "abc".into();
        assert_eq!(editor.apply_size(), Ok(()), "ignored while off");
        assert_eq!(editor.profile.desktop_size, [1920, 1080]);
        editor.profile.fixed_size = true;
        assert!(editor.apply_size().is_err());
        editor.size = "1601x900".into();
        assert_eq!(editor.apply_size(), Ok(()));
        assert_eq!(editor.profile.desktop_size, [1600, 900]);
    }

    #[test]
    fn fixed_size_hint_warns_when_screenshots_scale() {
        let (text, color) = fixed_size_hint("1920x1080").unwrap();
        assert_eq!(color, theme::MUTED);
        assert!(text.contains("every pixel"), "{text}");
        let (text, color) = fixed_size_hint("2560x1440").unwrap();
        assert_eq!(color, theme::WARNING);
        assert!(text.contains("scaled down to 1920x1080"), "{text}");
        assert_eq!(fixed_size_hint("2560"), None);
    }

    #[test]
    fn clipboard_shortcuts_work_in_local_text_fields() {
        let mut events = vec![
            key(Key::C, Modifiers::COMMAND),
            key(Key::X, Modifiers::COMMAND),
            key(Key::S, Modifiers::COMMAND),
            key(Key::C, Modifiers::NONE),
        ];
        assert!(!local_clipboard_shortcuts(&mut events));
        assert!(matches!(events[0], Event::Copy));
        assert!(matches!(events[1], Event::Cut));
        assert!(matches!(events[2], Event::Key { key: Key::S, .. }));
        assert!(matches!(events[3], Event::Key { key: Key::C, .. }));
        assert!(local_clipboard_shortcuts(&mut [key(
            Key::V,
            Modifiers::COMMAND
        )]));
        // Ctrl+Shift+V is not a paste.
        assert!(!local_clipboard_shortcuts(&mut [key(
            Key::V,
            Modifiers::COMMAND | Modifiers::SHIFT
        )]));
    }
}
