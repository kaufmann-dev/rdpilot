//! The MCP server `rdpilot-mcp`: Claude's computer-use toolset, carried out on the remote
//! desktop of a running rdpilot window.

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::control::endpoint::{self, Endpoint};
use crate::control::protocol::{Button, Point, Request, Response, ScrollDirection};
use crate::control::request;
use crate::screenshot::ScreenshotLimits;

const NOT_RUNNING: &str =
    "rdpilot is not running. Ask the user to start rdpilot and connect to the remote computer.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SessionParams {
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomParams {
    /// `[x0, y0, x1, y1]`: top-left and bottom-right corners in screenshot pixels.
    pub region: [i64; 4],
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ClickParams {
    /// `[x, y]` in screenshot pixels; without it the click happens where the cursor is.
    #[serde(default)]
    pub coordinate: Option<Point>,
    /// Modifier keys held during the click: `shift`, `ctrl`, `alt`, `super`, or a `+`-joined
    /// combination such as `ctrl+shift`.
    #[serde(default)]
    pub text: Option<String>,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DragParams {
    /// `[x, y]` where the drag starts.
    pub start_coordinate: Point,
    /// `[x, y]` where the drag ends.
    pub coordinate: Point,
    /// Modifier keys held during the drag.
    #[serde(default)]
    pub text: Option<String>,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveParams {
    /// `[x, y]` in screenshot pixels.
    pub coordinate: Point,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScrollParams {
    pub scroll_direction: ScrollDirection,
    /// Number of wheel clicks (default 3).
    #[serde(default)]
    pub scroll_amount: Option<u32>,
    /// `[x, y]` to scroll at; without it the scroll happens where the cursor is.
    #[serde(default)]
    pub coordinate: Option<Point>,
    /// Modifier keys held while scrolling, such as `ctrl` to zoom.
    #[serde(default)]
    pub text: Option<String>,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TypeParams {
    /// The text to type. Works with any keyboard layout; `\n` presses Enter.
    pub text: String,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyParams {
    /// A key or `+`-joined combination, such as `Return`, `ctrl+s`, `alt+Tab`, `super+r`.
    pub text: String,
    /// How often to press it, 1 to 100 (default 1).
    #[serde(default)]
    pub repeat: Option<u32>,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HoldKeyParams {
    /// A key or `+`-joined combination.
    pub text: String,
    /// Seconds to hold it, up to 300.
    pub duration: f64,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitParams {
    /// Seconds to wait, up to 300.
    pub duration: f64,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClipboardWriteParams {
    /// Text to put on the remote clipboard.
    pub text: String,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PowershellParams {
    /// The PowerShell script to run (Windows PowerShell 5.1, as the logged-on user).
    pub script: String,
    /// How long to wait for the result, in milliseconds (default 60000, at most 600000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Name of the rdpilot connection; only needed when several are open.
    #[serde(default)]
    pub session: Option<String>,
}

/// The MCP server.
#[derive(Clone)]
pub struct Bridge {
    limits: ScreenshotLimits,
    /// Fixed endpoints instead of discovering running apps (for tests).
    endpoints: Option<Vec<Endpoint>>,
    tool_router: ToolRouter<Self>,
}

impl Bridge {
    pub fn new(limits: ScreenshotLimits) -> Self {
        Self {
            limits,
            endpoints: None,
            tool_router: Self::tool_router(),
        }
    }

    /// A bridge that talks to one known endpoint.
    pub fn for_endpoint(limits: ScreenshotLimits, endpoint: Endpoint) -> Self {
        Self {
            endpoints: Some(vec![endpoint]),
            ..Self::new(limits)
        }
    }

    /// Finds the rdpilot window to work with.
    async fn resolve(&self, wanted: Option<&str>) -> Result<Endpoint, String> {
        let mut running = Vec::new();
        let endpoints = self.endpoints.clone().unwrap_or_else(endpoint::discover);
        for endpoint in endpoints {
            match request(&endpoint, &Request::Hello).await {
                Ok(Response::Hello { session, .. }) => running.push((endpoint, session)),
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    ) =>
                {
                    endpoint::remove_stale(&endpoint);
                }
                Err(_) => {}
            }
        }
        let names = || {
            running
                .iter()
                .filter_map(|(_, name)| name.as_deref())
                .map(|name| format!("\"{name}\""))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(wanted) = wanted.filter(|name| !name.trim().is_empty()) {
            return running
                .iter()
                .find(|(_, name)| {
                    name.as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(wanted.trim()))
                })
                .map(|(endpoint, _)| endpoint.clone())
                .ok_or_else(|| match running.is_empty() {
                    true => NOT_RUNNING.to_owned(),
                    false => format!(
                        "No open connection is called \"{wanted}\". Open ones: {}.",
                        names()
                    ),
                });
        }
        match running.len() {
            0 => Err(NOT_RUNNING.to_owned()),
            1 => Ok(running.remove(0).0),
            _ => {
                let connected: Vec<_> = running.iter().filter(|(_, name)| name.is_some()).collect();
                match connected.as_slice() {
                    [(endpoint, _)] => Ok(endpoint.clone()),
                    _ => Err(format!(
                        "Several rdpilot connections are open: {}. Pass the `session` parameter.",
                        names()
                    )),
                }
            }
        }
    }

    async fn call(
        &self,
        session: Option<String>,
        request_body: Request,
    ) -> Result<CallToolResult, ErrorData> {
        let endpoint = match self.resolve(session.as_deref()).await {
            Ok(endpoint) => endpoint,
            Err(message) => return Ok(CallToolResult::error(vec![ContentBlock::text(message)])),
        };
        Ok(match request(&endpoint, &request_body).await {
            Ok(Response::Text { text }) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Ok(Response::Image {
                png_base64, note, ..
            }) => CallToolResult::success(vec![
                ContentBlock::image(png_base64, "image/png"),
                ContentBlock::text(note),
            ]),
            Ok(Response::Error { message }) => {
                CallToolResult::error(vec![ContentBlock::text(message)])
            }
            Ok(Response::Hello { .. }) => {
                CallToolResult::error(vec![ContentBlock::text("unexpected answer from rdpilot")])
            }
            Err(error) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Could not reach rdpilot: {error}"
            ))]),
        })
    }

    async fn click(
        &self,
        params: ClickParams,
        button: Button,
        count: u8,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::Click {
            limits: self.limits,
            coordinate: params.coordinate,
            button,
            count,
            modifiers: params.text,
        };
        self.call(params.session, request).await
    }
}

#[tool_router]
impl Bridge {
    #[tool(
        description = "Take a screenshot of the remote desktop. It waits until the screen has stopped changing after the last action."
    )]
    async fn screenshot(
        &self,
        Parameters(params): Parameters<SessionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            params.session,
            Request::Screenshot {
                limits: self.limits,
            },
        )
        .await
    }

    #[tool(
        description = "Show a region of the screen at full resolution, scaled to fit the usual screenshot size. Coordinates for actions stay in full-screenshot pixels."
    )]
    async fn zoom(
        &self,
        Parameters(params): Parameters<ZoomParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::Zoom {
            limits: self.limits,
            region: params.region,
        };
        self.call(params.session, request).await
    }

    #[tool(description = "Click the left mouse button at a screenshot coordinate.")]
    async fn left_click(
        &self,
        Parameters(params): Parameters<ClickParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.click(params, Button::Left, 1).await
    }

    #[tool(description = "Click the right mouse button at a screenshot coordinate.")]
    async fn right_click(
        &self,
        Parameters(params): Parameters<ClickParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.click(params, Button::Right, 1).await
    }

    #[tool(description = "Click the middle mouse button at a screenshot coordinate.")]
    async fn middle_click(
        &self,
        Parameters(params): Parameters<ClickParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.click(params, Button::Middle, 1).await
    }

    #[tool(description = "Double-click the left mouse button at a screenshot coordinate.")]
    async fn double_click(
        &self,
        Parameters(params): Parameters<ClickParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.click(params, Button::Left, 2).await
    }

    #[tool(description = "Triple-click the left mouse button at a screenshot coordinate.")]
    async fn triple_click(
        &self,
        Parameters(params): Parameters<ClickParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.click(params, Button::Left, 3).await
    }

    #[tool(
        description = "Press the left mouse button at start_coordinate, move to coordinate and release it."
    )]
    async fn left_click_drag(
        &self,
        Parameters(params): Parameters<DragParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::Drag {
            limits: self.limits,
            start: params.start_coordinate,
            end: params.coordinate,
            modifiers: params.text,
        };
        self.call(params.session, request).await
    }

    #[tool(description = "Move the mouse cursor to a screenshot coordinate.")]
    async fn mouse_move(
        &self,
        Parameters(params): Parameters<MoveParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::MouseMove {
            limits: self.limits,
            coordinate: params.coordinate,
        };
        self.call(params.session, request).await
    }

    #[tool(
        description = "Press and hold the left mouse button where the cursor is. Move the cursor with mouse_move first."
    )]
    async fn left_mouse_down(
        &self,
        Parameters(params): Parameters<SessionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(params.session, Request::LeftButton { pressed: true })
            .await
    }

    #[tool(description = "Release the left mouse button where the cursor is.")]
    async fn left_mouse_up(
        &self,
        Parameters(params): Parameters<SessionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(params.session, Request::LeftButton { pressed: false })
            .await
    }

    #[tool(description = "Report where the mouse cursor is, in screenshot pixels.")]
    async fn cursor_position(
        &self,
        Parameters(params): Parameters<SessionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            params.session,
            Request::CursorPosition {
                limits: self.limits,
            },
        )
        .await
    }

    #[tool(description = "Scroll with the mouse wheel, optionally at a screenshot coordinate.")]
    async fn scroll(
        &self,
        Parameters(params): Parameters<ScrollParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::Scroll {
            limits: self.limits,
            coordinate: params.coordinate,
            direction: params.scroll_direction,
            amount: params.scroll_amount.unwrap_or(3),
            modifiers: params.text,
        };
        self.call(params.session, request).await
    }

    #[tool(
        description = "Type text into the focused control. Any characters work, whatever the keyboard layout. It types about 50 characters a second; for long text, use clipboard_write and paste it with ctrl+v."
    )]
    async fn r#type(
        &self,
        Parameters(params): Parameters<TypeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(params.session, Request::Type { text: params.text })
            .await
    }

    #[tool(
        description = "Press a key or key combination, such as `Return`, `ctrl+s`, `alt+Tab`, `super+r` or `ctrl+alt+Delete`."
    )]
    async fn key(
        &self,
        Parameters(params): Parameters<KeyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::Key {
            text: params.text,
            repeat: params.repeat.unwrap_or(1),
        };
        self.call(params.session, request).await
    }

    #[tool(description = "Hold a key or key combination down for a number of seconds.")]
    async fn hold_key(
        &self,
        Parameters(params): Parameters<HoldKeyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::HoldKey {
            text: params.text,
            seconds: params.duration,
        };
        self.call(params.session, request).await
    }

    #[tool(description = "Wait a number of seconds.")]
    async fn wait(
        &self,
        Parameters(params): Parameters<WaitParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            params.session,
            Request::Wait {
                seconds: params.duration,
            },
        )
        .await
    }

    #[tool(
        description = "Describe the open rdpilot connection: remote computer, screen and screenshot size, keyboard layout, clipboard, and whether the user paused the agent."
    )]
    async fn status(
        &self,
        Parameters(params): Parameters<SessionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            params.session,
            Request::Status {
                limits: self.limits,
            },
        )
        .await
    }

    #[tool(description = "Read the text on the remote computer's clipboard.")]
    async fn clipboard_read(
        &self,
        Parameters(params): Parameters<SessionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(params.session, Request::ClipboardRead).await
    }

    #[tool(
        description = "Run a PowerShell script on the remote computer and return its output. Faster and more exact than reading the screen, for example to read files, settings or processes. Nothing is installed: rdpilot opens the Run dialog (Win+R) and passes the script through the clipboard, so the remote clipboard is overwritten (and with it the user's local clipboard, which rdpilot keeps in sync) and a window may flash. Fails if the server blocks clipboard redirection or the Run dialog, or if security software stops it."
    )]
    async fn run_powershell(
        &self,
        Parameters(params): Parameters<PowershellParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let request = Request::RunPowershell {
            script: params.script,
            timeout_ms: params.timeout_ms.unwrap_or(60_000),
        };
        self.call(params.session, request).await
    }

    #[tool(
        description = "Put text on the remote computer's clipboard, ready to paste with ctrl+v. Faster than typing long texts."
    )]
    async fn clipboard_write(
        &self,
        Parameters(params): Parameters<ClipboardWriteParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(
            params.session,
            Request::ClipboardWrite { text: params.text },
        )
        .await
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "rdpilot",
    instructions = "This is your computer-use toolset. It operates a remote Windows desktop through the user's rdpilot RDP connection. Coordinates are pixels of the latest full screenshot, also after zoom. Screenshots wait until the screen has settled, so take one to see the result of your actions. End each group of actions with a screenshot. For exact information such as file contents, settings or processes, run_powershell is faster than screenshots. The user can watch and pause you at any time."
)]
impl ServerHandler for Bridge {}

/// Parses `1920x1080`.
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (width, height) = text
        .split_once(['x', 'X', '×'])
        .ok_or_else(|| format!("`{text}` is not a size like 1920x1080"))?;
    let parse = |value: &str| {
        value
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| *v >= 100)
            .ok_or_else(|| format!("`{text}` is not a size like 1920x1080"))
    };
    Ok((parse(width)?, parse(height)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_parse() {
        assert_eq!(parse_size("1920x1080"), Ok((1920, 1080)));
        assert_eq!(parse_size("1280×800"), Ok((1280, 800)));
        assert!(parse_size("big").is_err());
        assert!(parse_size("10x10").is_err());
    }
}
