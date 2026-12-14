//! `rdpilot-mcp`: an MCP server on stdin/stdout that lets an AI agent use the remote desktop of
//! a running rdpilot window.

use rdpilot::mcp::{Bridge, parse_size};
use rdpilot::screenshot::{ImageTier, ScreenshotLimits};
use rmcp::ServiceExt as _;

const HELP: &str = "\
rdpilot-mcp: lets an AI agent use the remote desktop of a running rdpilot window.

Register it once with your MCP client, for example:
  claude mcp add --scope user rdpilot -- /path/to/rdpilot-mcp

Options:
  --image-tier high|standard   image limits of the model: high for Claude 4.7 and later (default),
                               standard for older models
  --max-screenshot WxH         largest screenshot size (default 1920x1080)
  --help, --version";

fn parse_args() -> Result<ScreenshotLimits, String> {
    let mut limits = ScreenshotLimits::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (arg.clone(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or(format!("{name} needs a value"))
        };
        match name.as_str() {
            "--image-tier" => limits.tier = value()?.parse::<ImageTier>()?,
            "--max-screenshot" => {
                let (width, height) = parse_size(&value()?)?;
                limits.max_long = width.max(height);
                limits.max_short = width.min(height);
            }
            "--help" | "-h" => {
                println!("{HELP}");
                std::process::exit(0);
            }
            "--version" | "-V" => {
                println!("rdpilot-mcp {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`\n\n{HELP}")),
        }
    }
    Ok(limits)
}

fn main() -> std::process::ExitCode {
    let limits = match parse_args() {
        Ok(limits) => limits,
        Err(message) => {
            eprintln!("{message}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("rdpilot-mcp could not start: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async move {
        let service = Bridge::new(limits).serve(rmcp::transport::stdio()).await?;
        service.waiting().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rdpilot-mcp stopped: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
