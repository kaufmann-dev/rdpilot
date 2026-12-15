//! The window: saved connections, the connection dialogs, and the remote desktop itself.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::RenderState;
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Event, FontId, Frame, Key, Margin, Pos2, Rect,
    RichText, Stroke, TextureHandle, TextureOptions, Vec2, ViewportCommand, pos2, vec2,
};
use ironrdp_pdu::input::fast_path::FastPathInputEvent;

use crate::agent::Agent;
use crate::clipboard::NativeClipboard;
use crate::control::{self, endpoint::Endpoint};
use crate::display::{DesktopLayout, ResizeDebouncer, snap_to_pixel};
use crate::drive;
use crate::input::{self, HeldKeys, MouseButton, WheelAccumulator};
use crate::keymap::{Combination, Layout};
use crate::profile::{Profile, Security, Store, format_fingerprint};
use crate::render::DesktopTexture;
use crate::session::{ClipboardMode, Pointer, Session, SessionConfig, Status};
use crate::theme;

/// Keyboard layouts offered in the connection form.
const LAYOUTS: [(u32, &str); 4] = [
    (0x0407, "German (Germany)"),
    (0x0C07, "German (Austria)"),
    (0x0807, "German (Switzerland)"),
    (0x0409, "English (US)"),
];

/// Height of the strip at the top edge that reveals the toolbar.
const TOOLBAR_REVEAL: f32 = 6.0;
/// The agent's frame stays this long after its last action.
const AGENT_SHOWN_FOR: Duration = Duration::from_millis(1500);

pub struct App {
    runtime: tokio::runtime::Handle,
    agent: Arc<Agent>,
    /// Where `rdpilot-mcp` reaches this app, or why it cannot.
    control: Result<Endpoint, String>,
    show_claude_setup: bool,
    render_state: RenderState,
    store: Option<Store>,
    profiles: Vec<Profile>,
    notice: Option<String>,
    editor: Option<Editor>,
    prompt: Option<PasswordPrompt>,
    active: Option<ActiveSession>,
}

struct Editor {
    profile: Profile,
    server: String,
    password: String,
    is_new: bool,
    error: Option<String>,
}

struct PasswordPrompt {
    profile: Profile,
    password: String,
    remember: bool,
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
    toolbar: Option<Rect>,
    /// The bar shown while the agent acts.
    agent_bar: Option<Rect>,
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
        let layout = Layout::from_lcid(self.session.profile.keyboard_layout).0;
        if let Ok(combination) = Combination::parse(text, layout) {
            self.session.try_send(combination.tap_events());
        }
    }
}

/// What the user chose in a dialog, applied after the dialog is drawn.
enum Action {
    TrustCertificate {
        always: bool,
        endpoint: String,
        fingerprint: String,
    },
    Reconnect,
    CloseSession,
    ShowClaudeSetup,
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
            show_claude_setup: false,
            render_state,
            store,
            profiles,
            notice,
            editor: None,
            prompt: None,
            active: None,
        })
    }

    /// The open connection, if any.
    pub fn session(&self) -> Option<&Arc<Session>> {
        self.active.as_ref().map(|active| &active.session)
    }

    fn save_profiles(&mut self) {
        if let Some(store) = &self.store
            && let Err(error) = store.save_profiles(&self.profiles)
        {
            self.notice = Some(error.to_string());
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
        if let Some(active) = self.active.take() {
            self.close(active);
        }
        let ppp = ctx.pixels_per_point();
        let size = ctx.content_rect().size() * ppp;
        let layout = DesktopLayout::for_window(size.x.round() as u32, size.y.round() as u32, ppp);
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
            "{} – rdpilot",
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
            agent_bar: None,
            fullscreen: false,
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
            Action::ShowClaudeSetup => self.show_claude_setup = true,
            Action::CloseSession => {
                if let Some(active) = self.active.take() {
                    if active.fullscreen {
                        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                    }
                    self.close(active);
                }
                ctx.send_viewport_cmd(ViewportCommand::Title("rdpilot".into()));
            }
        }
    }

    // ── Start screen ──────────────────────────────────────────────────────────────────────

    fn start_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut connect = None;
        let mut edit = None;
        let mut delete = None;
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(Margin::same(24)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("rdpilot").size(22.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("New connection").clicked() {
                            self.editor = Some(Editor::new(Profile::default(), true));
                        }
                        if ui.button("Connect Claude…").clicked() {
                            self.show_claude_setup = true;
                        }
                    });
                });
                ui.add_space(theme::SPACING_LG);
                if let Some(notice) = &self.notice {
                    banner(
                        ui,
                        notice,
                        theme::WARNING,
                        theme::WARNING_BG,
                        theme::WARNING_BORDER,
                    );
                    ui.add_space(theme::SPACING);
                }
                if self.profiles.is_empty() {
                    ui.add_space(48.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No connections yet").size(16.0));
                        ui.label(
                            RichText::new(
                                "Add the computer you want to reach over Remote Desktop.",
                            )
                            .color(theme::MUTED),
                        );
                        ui.add_space(theme::SPACING);
                        if ui.button("New connection").clicked() {
                            self.editor = Some(Editor::new(Profile::default(), true));
                        }
                    });
                    return;
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (index, profile) in self.profiles.iter().enumerate() {
                        Frame::new()
                            .fill(theme::RAISED)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(theme::RADIUS as u8))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(profile.display_name())
                                                .size(15.0)
                                                .strong(),
                                        );
                                        let user = match (
                                            profile.domain.trim(),
                                            profile.username.trim(),
                                        ) {
                                            ("", user) => user.to_owned(),
                                            (domain, user) => format!("{domain}\\{user}"),
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "{}  ·  {user}  ·  {}",
                                                profile.endpoint(),
                                                profile.security.label()
                                            ))
                                            .color(theme::MUTED),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.button("Delete").clicked() {
                                                delete = Some(index);
                                            }
                                            if ui.button("Edit").clicked() {
                                                edit = Some(index);
                                            }
                                            if ui
                                                .button(RichText::new("Connect").strong())
                                                .clicked()
                                            {
                                                connect = Some(profile.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(theme::SPACING);
                    }
                });
            });
        if let Some(index) = edit {
            self.editor = Some(Editor::new(self.profiles[index].clone(), false));
        }
        if let Some(index) = delete {
            let removed = self.profiles.remove(index);
            removed.forget_password();
            self.save_profiles();
        }
        if let Some(profile) = connect {
            self.request_connect(&ctx, profile);
        }
    }

    fn editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let mut close = false;
        let mut save = false;
        egui::Modal::new(egui::Id::unique("editor")).show(ctx, |ui| {
            ui.set_width(420.0_f32.min(ctx.content_rect().width() - 40.0));
            ui.label(
                RichText::new(if editor.is_new { "New connection" } else { "Edit connection" })
                    .size(17.0)
                    .strong(),
            );
            ui.add_space(theme::SPACING);
            egui::Grid::new("editor_grid")
                .num_columns(2)
                .spacing(vec2(theme::SPACING_LG, theme::SPACING))
                .show(ui, |ui| {
                    let field = |ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str, password: bool| {
                        let label = ui.label(label);
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .hint_text(hint)
                                .password(password)
                                .desired_width(260.0),
                        )
                        .labelled_by(label.id);
                        ui.end_row();
                    };
                    field(ui, "Name", &mut editor.profile.name, "Work PC", false);
                    field(ui, "Server", &mut editor.server, "pc.example.com or pc:3389", false);
                    field(ui, "Domain", &mut editor.profile.domain, "optional", false);
                    field(ui, "User name", &mut editor.profile.username, "", false);
                    let hint = if editor.is_new { "" } else { "unchanged" };
                    field(ui, "Password", &mut editor.password, hint, true);
                    ui.label("");
                    ui.checkbox(&mut editor.profile.remember_password, "Remember password in the system keychain");
                    ui.end_row();
                    ui.label("Security");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut editor.profile.security, Security::Nla, "NLA");
                        ui.radio_value(&mut editor.profile.security, Security::Tls, "TLS");
                    });
                    ui.end_row();
                    let keyboard = ui.label("Keyboard");
                    let current = LAYOUTS
                        .iter()
                        .find(|(id, _)| *id == editor.profile.keyboard_layout)
                        .map_or_else(|| format!("0x{:04X}", editor.profile.keyboard_layout), |(_, name)| (*name).to_owned());
                    egui::ComboBox::from_id_salt("layout")
                        .selected_text(current)
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            for (id, name) in LAYOUTS {
                                ui.selectable_value(&mut editor.profile.keyboard_layout, id, name);
                            }
                        })
                        .response
                        .labelled_by(keyboard.id);
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(
                        &mut editor.profile.share_folder,
                        format!("Share a folder with the remote computer ({})", drive::REMOTE_PATH),
                    );
                    ui.end_row();
                });
            ui.label(
                RichText::new("TLS: for servers without Network Level Authentication; you sign in at the Windows logon screen.")
                    .color(theme::MUTED)
                    .size(12.0),
            );
            if let Some(error) = &editor.error {
                ui.add_space(theme::SPACING);
                ui.colored_label(theme::ERROR, error);
            }
            ui.add_space(theme::SPACING_LG);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Save").strong()).clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if save {
            match editor.apply_server() {
                Ok(()) => {
                    let editor = self.editor.take().expect("editor is open");
                    self.store_editor(editor);
                }
                Err(error) => editor.error = Some(error),
            }
        } else if close {
            self.editor = None;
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
        match self.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(existing) => *existing = profile,
            None => self.profiles.push(profile),
        }
        self.save_profiles();
    }

    fn password_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let mut connect = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("password")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(
                RichText::new(format!("Connect to {}", prompt.profile.display_name()))
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(theme::SPACING);
            let label = ui.label("Password");
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut prompt.password)
                        .password(true)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            field.request_focus();
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                connect = true;
            }
            ui.checkbox(&mut prompt.remember, "Remember password");
            ui.add_space(theme::SPACING);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Connect").strong()).clicked() {
                    connect = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if connect {
            let prompt = self.prompt.take().expect("prompt is open");
            let mut profile = prompt.profile;
            if prompt.remember != profile.remember_password {
                profile.remember_password = prompt.remember;
                if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == profile.id) {
                    existing.remember_password = prompt.remember;
                }
                self.save_profiles();
            }
            if prompt.remember
                && let Err(error) = profile.save_password(&prompt.password)
            {
                self.notice = Some(format!("The password could not be saved: {error}"));
            }
            let accepted = self.pinned(&profile);
            self.connect(ctx, profile, prompt.password, accepted);
        } else if cancel {
            self.prompt = None;
        }
    }

    // ── Session view ──────────────────────────────────────────────────────────────────────

    fn session_view(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let ctx = ui.ctx().clone();
        let render_state = self.render_state.clone();
        let agent = Arc::clone(&self.agent);
        let active = self.active.as_mut()?;
        let status = active.session.status();
        let ppp = ctx.pixels_per_point();
        let mut action = None;

        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::CANVAS))
            .show(ui, |ui| {
                let area = ui.max_rect();
                let physical = area.size() * ppp;
                let wanted = DesktopLayout::for_window(
                    physical.x.round() as u32,
                    physical.y.round() as u32,
                    ppp,
                );
                if status.is_connected() {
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
                    // Shown 1:1 when it fits, which is the normal case because the remote desktop
                    // follows the window; scaled only while a new size is on its way.
                    let natural = vec2(desktop_width as f32, desktop_height as f32) / ppp;
                    let fits = natural.x <= area.width() + 0.5 && natural.y <= area.height() + 0.5;
                    let size = if fits {
                        natural
                    } else {
                        natural * (area.width() / natural.x).min(area.height() / natural.y)
                    };
                    let min = area.center() - size / 2.0;
                    let min = pos2(snap_to_pixel(min.x, ppp), snap_to_pixel(min.y, ppp));
                    let rect = Rect::from_min_size(min, size);
                    let filter = if fits {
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
                    if !fits {
                        chip(
                            ui,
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

                action = status_overlay(ui, area, &status, active.session.profile.display_name());
            });

        if action.is_none() && status.is_connected() {
            action = toolbar(&ctx, active, &agent);
            active.agent_bar = agent_bar(&ctx, &agent);
        } else {
            active.toolbar = None;
            active.agent_bar = None;
        }
        action
    }

    fn claude_setup_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_claude_setup {
            return;
        }
        let bridge = claude_bridge_path();
        let code = format!(
            "claude mcp add --scope user rdpilot -- \"{}\"",
            bridge.display()
        );
        let desktop = serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": { "rdpilot": { "command": bridge.display().to_string() } }
        }))
        .unwrap_or_default();
        let mut close = false;
        egui::Modal::new(egui::Id::unique("claude_setup")).show(ctx, |ui| {
            ui.set_width(560.0_f32.min(ctx.content_rect().width() - 40.0));
            ui.label(RichText::new("Connect Claude").size(17.0).strong());
            ui.add_space(theme::SPACING_SM);
            ui.label(
                "Register rdpilot's MCP server once. While a connection is open here, Claude can then see and \
                 control the remote desktop. Nothing is installed on the remote computer.",
            );
            ui.add_space(theme::SPACING);
            match &self.control {
                Ok(_) => ui.colored_label(theme::SUCCESS, "rdpilot is ready for the agent."),
                Err(error) => ui.colored_label(theme::ERROR, format!("The agent cannot reach rdpilot: {error}")),
            };
            ui.add_space(theme::SPACING);
            let snippet = |ui: &mut egui::Ui, title: &str, text: &str| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).strong());
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(text.to_owned());
                    }
                });
                Frame::new()
                    .fill(theme::WELL)
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(theme::RADIUS_SM as u8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(text).font(FontId::monospace(12.0)));
                    });
                ui.add_space(theme::SPACING);
            };
            snippet(ui, "Claude Code (terminal)", &code);
            snippet(ui, "Claude Desktop (claude_desktop_config.json)", &desktop);
            ui.label(
                RichText::new("The blue frame shows when the agent acts. Your mouse and keyboard pause while it does; Stop agent ends it at once.")
                    .color(theme::MUTED)
                    .size(12.0),
            );
            ui.add_space(theme::SPACING);
            if ui.button("Close").clicked() {
                close = true;
            }
        });
        if close {
            self.show_claude_setup = false;
        }
    }
}

impl Editor {
    fn new(profile: Profile, is_new: bool) -> Self {
        let server = if profile.port == 3389 || profile.host.is_empty() {
            profile.host.clone()
        } else {
            profile.endpoint()
        };
        Self {
            profile,
            server,
            password: String::new(),
            is_new,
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
}

fn draw_pointer(
    ui: &egui::Ui,
    ctx: &egui::Context,
    active: &mut ActiveSession,
    surface: Surface,
    ppp: f32,
) {
    let hover = ctx
        .pointer_hover_pos()
        .filter(|pos| surface.rect.contains(*pos));
    let over_toolbar = hover
        .zip(active.toolbar)
        .is_some_and(|(pos, toolbar)| toolbar.contains(pos));
    let Some(pos) = hover.filter(|_| !over_toolbar) else {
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

fn status_overlay(ui: &mut egui::Ui, area: Rect, status: &Status, name: &str) -> Option<Action> {
    let mut action = None;
    let card = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
        let width = 420.0_f32.min(area.width() - 40.0);
        egui::Area::new(egui::Id::unique("status_card"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(theme::RAISED)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(CornerRadius::same(theme::RADIUS as u8))
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        add(ui);
                    });
            });
    };
    match status {
        Status::Connected => {}
        Status::Connecting => card(ui, &mut |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Connecting to {name}…"));
            });
            if ui.button("Cancel").clicked() {
                action = Some(Action::CloseSession);
            }
        }),
        Status::Reconnecting { attempt, maximum } => card(ui, &mut |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!(
                    "Connection lost, reconnecting ({attempt} of {maximum})…"
                ));
            });
            if ui.button("Disconnect").clicked() {
                action = Some(Action::CloseSession);
            }
        }),
        Status::UntrustedCertificate {
            endpoint,
            fingerprint,
        } => card(ui, &mut |ui| {
            ui.label(
                RichText::new("Unknown server certificate")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(theme::SPACING_SM);
            ui.label(format!(
                "The identity of {endpoint} cannot be verified. Compare the fingerprint with the one shown on the server before trusting it."
            ));
            ui.add_space(theme::SPACING_SM);
            ui.label(
                RichText::new(format_fingerprint(fingerprint))
                    .font(FontId::monospace(12.0))
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(theme::SPACING);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Always trust").strong()).clicked() {
                    action = Some(Action::TrustCertificate {
                        always: true,
                        endpoint: endpoint.clone(),
                        fingerprint: fingerprint.clone(),
                    });
                }
                if ui.button("Trust once").clicked() {
                    action = Some(Action::TrustCertificate {
                        always: false,
                        endpoint: endpoint.clone(),
                        fingerprint: fingerprint.clone(),
                    });
                }
                if ui.button("Cancel").clicked() {
                    action = Some(Action::CloseSession);
                }
            });
        }),
        Status::Failed(message) => card(ui, &mut |ui| {
            ui.label(
                RichText::new("Connection failed")
                    .size(16.0)
                    .strong()
                    .color(theme::ERROR),
            );
            ui.add_space(theme::SPACING_SM);
            ui.label(message);
            ui.add_space(theme::SPACING);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Try again").strong()).clicked() {
                    action = Some(Action::Reconnect);
                }
                if ui.button("Close").clicked() {
                    action = Some(Action::CloseSession);
                }
            });
        }),
        Status::Disconnected => card(ui, &mut |ui| {
            ui.label(RichText::new("Disconnected").size(16.0).strong());
            ui.add_space(theme::SPACING);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Reconnect").strong()).clicked() {
                    action = Some(Action::Reconnect);
                }
                if ui.button("Close").clicked() {
                    action = Some(Action::CloseSession);
                }
            });
        }),
    }
    action
}

/// The toolbar at the top edge, shown while the mouse is there.
fn toolbar(ctx: &egui::Context, active: &mut ActiveSession, agent: &Agent) -> Option<Action> {
    let content = ctx.content_rect();
    let hover = ctx.pointer_hover_pos();
    let near_top = hover.is_some_and(|pos| pos.y <= content.top() + TOOLBAR_REVEAL);
    let over_bar = hover
        .zip(active.toolbar)
        .is_some_and(|(pos, bar)| bar.expand(8.0).contains(pos));
    if !near_top && !over_bar {
        active.toolbar = None;
        return None;
    }
    let mut action = None;
    let response = egui::Area::new(egui::Id::unique("toolbar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, vec2(0.0, 6.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::OVERLAY_BG)
                .stroke(Stroke::new(1.0, theme::OVERLAY_BORDER))
                .corner_radius(CornerRadius::same(theme::RADIUS as u8))
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(active.session.profile.display_name()).strong());
                        ui.separator();
                        let label = if active.fullscreen {
                            "Exit full screen"
                        } else {
                            "Full screen"
                        };
                        if ui.button(label).on_hover_text("Ctrl+Alt+Enter").clicked() {
                            active.fullscreen = !active.fullscreen;
                            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(active.fullscreen));
                        }
                        if ui.button("Ctrl+Alt+Del").clicked() {
                            active.send_combination("ctrl+alt+Delete");
                        }
                        if ui.button("Win").clicked() {
                            active.send_combination("super");
                        }
                        ui.separator();
                        let (label, hint) = if agent.is_enabled() {
                            (
                                "Stop agent",
                                "The agent may control this desktop. Click to stop it.",
                            )
                        } else {
                            (
                                "Allow agent",
                                "The agent is paused. Click to let it control this desktop again.",
                            )
                        };
                        if ui.button(label).on_hover_text(hint).clicked() {
                            agent.set_enabled(!agent.is_enabled());
                        }
                        if ui.button("Connect Claude…").clicked() {
                            action = Some(Action::ShowClaudeSetup);
                        }
                        if let Some(folder) = &active.session.shared_folder
                            && ui
                                .button("Shared folder")
                                .on_hover_text(format!(
                                    "{} on this computer is {} on the remote one.",
                                    folder.display(),
                                    drive::REMOTE_PATH
                                ))
                                .clicked()
                        {
                            drive::reveal(folder);
                        }
                        ui.separator();
                        if ui.button("Disconnect").clicked() {
                            action = Some(Action::CloseSession);
                        }
                    });
                });
        });
    active.toolbar = Some(response.response.rect);
    action
}

/// While the agent acts: what is happening and a button to stop it.
fn agent_bar(ctx: &egui::Context, agent: &Agent) -> Option<Rect> {
    if !agent.active_within(AGENT_SHOWN_FOR) {
        return None;
    }
    let response = egui::Area::new(egui::Id::unique("agent_bar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -10.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::OVERLAY_BG)
                .stroke(Stroke::new(1.0, theme::AGENT))
                .corner_radius(CornerRadius::same(theme::RADIUS as u8))
                .inner_margin(Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::AGENT, "Agent is in control");
                        if ui.button("Stop agent").clicked() {
                            agent.set_enabled(false);
                        }
                    });
                });
        });
    Some(response.response.rect)
}

/// `rdpilot-mcp`, installed next to this program.
fn claude_bridge_path() -> std::path::PathBuf {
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

fn chip(ui: &egui::Ui, anchor: Pos2, align: Align2, text: &str) {
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        FontId::proportional(12.0),
        theme::TEXT_SECONDARY,
    );
    let rect = align.anchor_size(anchor, galley.size() + vec2(12.0, 6.0));
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::RADIUS_SM as u8),
        theme::OVERLAY_CHIP_BG,
    );
    painter.galley(rect.min + vec2(6.0, 3.0), galley, theme::TEXT_SECONDARY);
}

fn banner(ui: &mut egui::Ui, text: &str, color: Color32, fill: Color32, border: Color32) {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(theme::RADIUS as u8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.colored_label(color, text);
        });
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if self.editor.is_some() || self.prompt.is_some() || self.show_claude_setup {
            return;
        }
        // While the agent sends input, the human's input is not forwarded (the toolbar and the
        // agent's stop button keep working).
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
        let overlays = [active.toolbar, active.agent_bar];
        let over_toolbar = |pos: Pos2| overlays.iter().flatten().any(|bar| bar.contains(pos));

        raw_input.events.retain(|event| match event {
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
                if let Some(scancode) = input::scancode(physical_key.unwrap_or(*key)) {
                    events.extend(active.keys.key(scancode, *pressed));
                }
                false
            }
            Event::Text(_) | Event::Paste(_) | Event::Copy | Event::Cut | Event::Ime(_) => {
                typing_locally
            }
            Event::PointerMoved(pos) => {
                if !over_toolbar(*pos)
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
                    if over_toolbar(*pos) {
                        return true;
                    }
                    let Some((x, y)) = surface.desktop_position(*pos) else {
                        return true;
                    };
                    active.buttons.push(button);
                    active.last_mouse = Some((x, y));
                    events.push(input::mouse_button(button, true, x, y));
                    false
                } else if let Some(index) = active.buttons.iter().position(|held| *held == button) {
                    active.buttons.remove(index);
                    let (x, y) = surface.clamped(*pos);
                    events.push(input::mouse_button(button, false, x, y));
                    false
                } else {
                    true
                }
            }
            Event::MouseWheel { unit, delta, .. } => {
                let Some((x, y)) = active.last_mouse.filter(|_| {
                    ctx.pointer_hover_pos()
                        .is_some_and(|pos| surface.rect.contains(pos) && !over_toolbar(pos))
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
        });
        if toggle_fullscreen {
            active.fullscreen = !active.fullscreen;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(active.fullscreen));
        }
        if agent_busy {
            events.clear();
        }
        if !events.is_empty() {
            active.session.try_send(events);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(again) = self
            .active
            .as_mut()
            .and_then(|active| active.clipboard.as_mut())
            .and_then(NativeClipboard::poll)
        {
            ctx.request_repaint_after(again);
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
        self.claude_setup_dialog(&ctx);
    }

    fn on_exit(&mut self) {
        if let Some(active) = self.active.take() {
            self.close(active);
        }
    }
}
