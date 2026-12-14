//! Messages between `rdpilot-mcp` and the running app: one JSON object per line, one answer
//! per request.

use serde::{Deserialize, Serialize};

use crate::screenshot::ScreenshotLimits;

/// The longest message either side accepts.
pub const MAX_MESSAGE: u64 = 64 * 1024 * 1024;

/// A point in screenshot pixels.
pub type Point = [i64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Hello,
    Status {
        limits: ScreenshotLimits,
    },
    Screenshot {
        limits: ScreenshotLimits,
    },
    Zoom {
        limits: ScreenshotLimits,
        region: [i64; 4],
    },
    Click {
        limits: ScreenshotLimits,
        coordinate: Option<Point>,
        button: Button,
        count: u8,
        modifiers: Option<String>,
    },
    Drag {
        limits: ScreenshotLimits,
        start: Point,
        end: Point,
        modifiers: Option<String>,
    },
    MouseMove {
        limits: ScreenshotLimits,
        coordinate: Point,
    },
    /// Presses or releases the left button where the cursor is.
    LeftButton {
        pressed: bool,
    },
    CursorPosition {
        limits: ScreenshotLimits,
    },
    Scroll {
        limits: ScreenshotLimits,
        coordinate: Option<Point>,
        direction: ScrollDirection,
        amount: u32,
        modifiers: Option<String>,
    },
    Type {
        text: String,
    },
    Key {
        text: String,
        repeat: u32,
    },
    HoldKey {
        text: String,
        seconds: f64,
    },
    Wait {
        seconds: f64,
    },
    ClipboardRead,
    ClipboardWrite {
        text: String,
    },
    RunPowershell {
        script: String,
        timeout_ms: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Response {
    Hello {
        version: String,
        /// Name of the open connection, if any.
        session: Option<String>,
    },
    Text {
        text: String,
    },
    Image {
        png_base64: String,
        width: u32,
        height: u32,
        note: String,
    },
    Error {
        message: String,
    },
}

impl Response {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_tagged_json() {
        let request = Request::Click {
            limits: ScreenshotLimits::default(),
            coordinate: Some([10, 20]),
            button: Button::Left,
            count: 2,
            modifiers: Some("ctrl".into()),
        };
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.starts_with(r#"{"op":"click""#), "{json}");
        assert!(!json.contains('\n'));
        assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), request);
        let response = Response::error("nope");
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"result":"error","message":"nope"}"#
        );
    }
}
