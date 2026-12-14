//! The local control socket: the running app listens, `rdpilot-mcp` connects.

pub mod endpoint;
pub mod protocol;

use std::io;
use std::sync::Arc;

use interprocess::local_socket::ListenerOptions;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::tokio::prelude::*;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tracing::{debug, info, warn};

use crate::agent::Agent;
use endpoint::Endpoint;
use protocol::{MAX_MESSAGE, Request, Response};

/// Starts listening for `rdpilot-mcp` on `runtime`. The endpoint is removed when the runtime
/// shuts down.
pub fn serve(runtime: &tokio::runtime::Handle, agent: Arc<Agent>) -> io::Result<Endpoint> {
    serve_at(runtime, agent, Endpoint::for_process(std::process::id())?)
}

/// Listens at a given endpoint.
pub fn serve_at(
    runtime: &tokio::runtime::Handle,
    agent: Arc<Agent>,
    endpoint: Endpoint,
) -> io::Result<Endpoint> {
    let listener = {
        let _guard = runtime.enter();
        ListenerOptions::new()
            .name(endpoint.name()?)
            .try_overwrite(true)
            .create_tokio()?
    };
    info!(endpoint = %endpoint.address.display(), "agent control socket ready");
    runtime.spawn(async move {
        loop {
            match listener.accept().await {
                Ok(stream) => {
                    let agent = Arc::clone(&agent);
                    tokio::spawn(async move {
                        if let Err(error) = handle_connection(stream, agent).await {
                            debug!(%error, "control connection ended");
                        }
                    });
                }
                Err(error) => {
                    warn!(%error, "control socket stopped accepting");
                    break;
                }
            }
        }
    });
    Ok(endpoint)
}

async fn handle_connection(stream: Stream, agent: Arc<Agent>) -> io::Result<()> {
    let mut reader = BufReader::new(&stream);
    let mut send = &stream;
    while let Some(line) = read_message(&mut reader).await? {
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(request) => agent.handle(request).await,
            Err(error) => Response::error(format!("invalid request: {error}")),
        };
        write_message(&mut send, &response).await?;
    }
    Ok(())
}

/// Reads one line; `None` at the end of the stream.
pub async fn read_message<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
) -> io::Result<Option<String>> {
    let mut line = String::new();
    let read = (&mut *reader)
        .take(MAX_MESSAGE)
        .read_line(&mut line)
        .await?;
    if read == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too long or cut off",
        ));
    }
    Ok(Some(line))
}

pub async fn write_message<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    message: &impl serde::Serialize,
) -> io::Result<()> {
    let mut json = serde_json::to_vec(message).map_err(io::Error::other)?;
    json.push(b'\n');
    writer.write_all(&json).await?;
    writer.flush().await
}

/// Sends one request to a running app and returns its answer.
pub async fn request(endpoint: &Endpoint, request: &Request) -> io::Result<Response> {
    let stream = Stream::connect(endpoint.name()?).await?;
    let mut writer = &stream;
    write_message(&mut writer, request).await?;
    let mut reader = BufReader::new(&stream);
    let line = read_message(&mut reader).await?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "rdpilot closed the connection",
        )
    })?;
    serde_json::from_str(&line).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
