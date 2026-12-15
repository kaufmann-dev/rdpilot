//! Clipboard redirection: the local system clipboard keeps working in both directions, and the
//! agent can read and write the remote clipboard through the same channel.
//!
//! The native backend of the platform is wrapped. Its callbacks pass through unless the agent
//! owns the clipboard or waits for remote text, and its outgoing messages are watched to learn
//! when the local clipboard takes over again.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ironrdp_client::rdp::RdpInputSender;
use ironrdp_cliprdr::backend::{
    ClipboardMessage, ClipboardMessageProxy, CliprdrBackend, CliprdrBackendFactory,
};
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FileDescriptor, FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp_core::{IntoOwned as _, impl_as_any};
use thiserror::Error;
use tokio::sync::{oneshot, watch};
use tracing::debug;

/// How long the remote has to answer a request for its clipboard text.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ClipboardError {
    #[error(
        "the clipboard channel is not open (clipboard redirection may be disabled on the server)"
    )]
    NotReady,
    #[error("the remote clipboard holds no text")]
    NoText,
    #[error("the remote computer did not hand over its clipboard in time")]
    Timeout,
    #[error("the remote computer refused to hand over its clipboard")]
    Refused,
    #[error("the session is closed")]
    Closed,
}

/// Something that delivers clipboard messages to the session; the real one is the
/// [`RdpInputSender`], tests use a recorder.
pub trait MessageSink: Send + Sync + 'static {
    fn send(&self, message: ClipboardMessage) -> bool;
}

impl MessageSink for RdpInputSender {
    fn send(&self, message: ClipboardMessage) -> bool {
        self.send_clipboard(message).is_ok()
    }
}

#[derive(Default)]
struct State {
    ready: bool,
    /// Formats the remote clipboard offers.
    remote_formats: Vec<ClipboardFormatId>,
    /// While set, the agent owns the clipboard and answers the remote with this text.
    agent_text: Option<String>,
    /// The native backend asked for remote data and waits for the answer.
    native_waiting: bool,
    /// The agent asked for remote text.
    agent_waiting: Option<oneshot::Sender<Result<String, ClipboardError>>>,
}

/// The part shared between the channel, the native backend and the agent.
pub struct ClipboardHub {
    state: Mutex<State>,
    sink: Box<dyn MessageSink>,
    /// Counts remote clipboard changes.
    remote_changes: watch::Sender<u64>,
}

impl std::fmt::Debug for ClipboardHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardHub").finish_non_exhaustive()
    }
}

impl ClipboardHub {
    pub fn new(sink: impl MessageSink) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            sink: Box::new(sink),
            remote_changes: watch::channel(0).0,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_ready(&self) -> bool {
        self.lock().ready
    }

    /// Notified whenever the remote clipboard changes.
    pub fn subscribe_remote_changes(&self) -> watch::Receiver<u64> {
        self.remote_changes.subscribe()
    }

    /// Puts `text` on the remote clipboard.
    pub fn write(&self, text: String) -> Result<(), ClipboardError> {
        let mut state = self.lock();
        if !state.ready {
            return Err(ClipboardError::NotReady);
        }
        state.agent_text = Some(text);
        drop(state);
        let formats = vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)];
        if self.sink.send(ClipboardMessage::SendInitiateCopy(formats)) {
            Ok(())
        } else {
            Err(ClipboardError::Closed)
        }
    }

    /// Reads the text on the remote clipboard.
    pub async fn read(&self) -> Result<String, ClipboardError> {
        let deadline = tokio::time::Instant::now() + READ_TIMEOUT;
        let receiver = loop {
            {
                let mut state = self.lock();
                if !state.ready {
                    return Err(ClipboardError::NotReady);
                }
                if let Some(text) = &state.agent_text {
                    // The agent's own text is what the remote clipboard holds.
                    return Ok(text.clone());
                }
                if !state
                    .remote_formats
                    .contains(&ClipboardFormatId::CF_UNICODETEXT)
                {
                    return Err(ClipboardError::NoText);
                }
                // Only one request may be outstanding, because answers do not say what they answer.
                if !state.native_waiting && state.agent_waiting.is_none() {
                    let (sender, receiver) = oneshot::channel();
                    state.agent_waiting = Some(sender);
                    break receiver;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(ClipboardError::Timeout);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        // However this read ends (answer, timeout, cancellation), it stops waiting, so a late
        // answer goes to the system clipboard and the next read can ask again.
        let _waiting = AgentWaiting(self);
        if !self.sink.send(ClipboardMessage::SendInitiatePaste(
            ClipboardFormatId::CF_UNICODETEXT,
        )) {
            return Err(ClipboardError::Closed);
        }
        match tokio::time::timeout_at(deadline, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(ClipboardError::Closed),
            Err(_) => Err(ClipboardError::Timeout),
        }
    }

    /// A proxy for the native backend's outgoing messages.
    pub fn native_proxy(self: &Arc<Self>) -> NativeProxy {
        NativeProxy {
            hub: Arc::clone(self),
        }
    }

    /// The factory to hand to the RDP client, wrapping the native backend's factory. `stub`
    /// tells that the native backend is a placeholder without a system clipboard.
    pub fn factory(
        self: &Arc<Self>,
        native: Box<dyn CliprdrBackendFactory + Send>,
        stub: bool,
    ) -> Box<dyn CliprdrBackendFactory + Send> {
        Box::new(MuxFactory {
            hub: Arc::clone(self),
            native,
            stub,
        })
    }
}

/// Clears the agent's outstanding request when dropped.
struct AgentWaiting<'a>(&'a ClipboardHub);

impl Drop for AgentWaiting<'_> {
    fn drop(&mut self) {
        self.0.lock().agent_waiting = None;
    }
}

/// Watches what the native backend sends.
#[derive(Debug, Clone)]
pub struct NativeProxy {
    hub: Arc<ClipboardHub>,
}

impl ClipboardMessageProxy for NativeProxy {
    fn send_clipboard_message(&self, message: ClipboardMessage) {
        {
            let mut state = self.hub.lock();
            match &message {
                // The local clipboard changed: it owns the clipboard again.
                ClipboardMessage::SendInitiateCopy(_) => state.agent_text = None,
                ClipboardMessage::SendInitiatePaste(_) => state.native_waiting = true,
                _ => {}
            }
        }
        if !self.hub.sink.send(message) {
            debug!("clipboard message dropped: the session is closed");
        }
    }
}

struct MuxFactory {
    hub: Arc<ClipboardHub>,
    native: Box<dyn CliprdrBackendFactory + Send>,
    stub: bool,
}

impl CliprdrBackendFactory for MuxFactory {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(MuxBackend {
            hub: Arc::clone(&self.hub),
            native: self.native.build_cliprdr_backend(),
            stub: self.stub,
        })
    }
}

#[derive(Debug)]
pub struct MuxBackend {
    hub: Arc<ClipboardHub>,
    native: Box<dyn CliprdrBackend>,
    stub: bool,
}

impl_as_any!(MuxBackend);

impl MuxBackend {
    #[cfg(test)]
    fn new(hub: Arc<ClipboardHub>, native: Box<dyn CliprdrBackend>, stub: bool) -> Self {
        Self { hub, native, stub }
    }
}

impl CliprdrBackend for MuxBackend {
    fn temporary_directory(&self) -> &str {
        self.native.temporary_directory()
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        self.native.client_capabilities()
    }

    fn on_ready(&mut self) {
        {
            // After a reconnect the channel starts over: nothing is waiting for an answer.
            let mut state = self.hub.lock();
            state.ready = true;
            state.native_waiting = false;
            state.agent_waiting = None;
            state.remote_formats.clear();
        }
        self.native.on_ready();
    }

    fn on_request_format_list(&mut self) {
        // The channel only becomes ready after a format list, so one is always sent: the
        // agent's text, the system clipboard's formats, or an empty list without a system
        // clipboard.
        if self.hub.lock().agent_text.is_some() {
            let formats = vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)];
            self.hub
                .sink
                .send(ClipboardMessage::SendInitiateCopy(formats));
        } else if self.stub {
            self.hub
                .sink
                .send(ClipboardMessage::SendInitiateCopy(Vec::new()));
        } else {
            self.native.on_request_format_list();
        }
    }

    fn on_format_list_response(&mut self, ok: bool) {
        self.native.on_format_list_response(ok);
    }

    fn on_process_negotiated_capabilities(
        &mut self,
        capabilities: ClipboardGeneralCapabilityFlags,
    ) {
        self.native.on_process_negotiated_capabilities(capabilities);
    }

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        {
            let mut state = self.hub.lock();
            state.remote_formats = available_formats.iter().map(|format| format.id).collect();
            // Something was copied on the remote computer, which now owns the clipboard.
            state.agent_text = None;
        }
        self.hub.remote_changes.send_modify(|changes| *changes += 1);
        self.native.on_remote_copy(available_formats);
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let agent_text = self.hub.lock().agent_text.clone();
        match agent_text {
            Some(text) => {
                let response = if request.format == ClipboardFormatId::CF_UNICODETEXT {
                    FormatDataResponse::new_unicode_string(&text)
                } else {
                    FormatDataResponse::new_error()
                };
                self.hub
                    .sink
                    .send(ClipboardMessage::SendFormatData(response.into_owned()));
            }
            None => self.native.on_format_data_request(request),
        }
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let waiting = {
            let mut state = self.hub.lock();
            match state.agent_waiting.take() {
                Some(sender) => Some(sender),
                None => {
                    state.native_waiting = false;
                    None
                }
            }
        };
        match waiting {
            Some(sender) => {
                let result = if response.is_error() {
                    Err(ClipboardError::Refused)
                } else {
                    response
                        .to_unicode_string()
                        .map_err(|_| ClipboardError::NoText)
                };
                let _ = sender.send(result);
            }
            None => self.native.on_format_data_response(response),
        }
    }

    fn on_file_contents_request(&mut self, request: FileContentsRequest) {
        self.native.on_file_contents_request(request);
    }

    fn on_file_contents_response(&mut self, response: FileContentsResponse<'_>) {
        self.native.on_file_contents_response(response);
    }

    fn on_lock(&mut self, data_id: LockDataId) {
        self.native.on_lock(data_id);
    }

    fn on_unlock(&mut self, data_id: LockDataId) {
        self.native.on_unlock(data_id);
    }

    fn on_remote_file_list(&mut self, files: &[FileDescriptor], clip_data_id: Option<u32>) {
        self.native.on_remote_file_list(files, clip_data_id);
    }

    fn on_outgoing_locks_cleared(&mut self, clip_data_ids: &[LockDataId]) {
        self.native.on_outgoing_locks_cleared(clip_data_ids);
    }

    fn on_outgoing_locks_expired(&mut self, clip_data_ids: &[LockDataId]) {
        self.native.on_outgoing_locks_expired(clip_data_ids);
    }
}

/// The platform's clipboard object. It belongs to the thread that created it (the UI thread)
/// and must live as long as the session.
pub struct NativeClipboard {
    #[cfg(windows)]
    _inner: ironrdp_cliprdr_native::WinClipboard,
    #[cfg(target_os = "linux")]
    _inner: ironrdp_cliprdr_native::LinuxClipboard,
    #[cfg(target_os = "macos")]
    inner: ironrdp_cliprdr_native::MacClipboard,
}

impl NativeClipboard {
    /// Creates the platform clipboard; `None` when the desktop has none, which leaves
    /// clipboard redirection to the agent only.
    pub fn create(proxy: NativeProxy) -> (Option<Self>, Box<dyn CliprdrBackendFactory + Send>) {
        #[cfg(windows)]
        let created = ironrdp_cliprdr_native::WinClipboard::new(proxy)
            .map(|inner| {
                let factory = inner.backend_factory();
                (Self { _inner: inner }, factory)
            })
            .map_err(|error| error.to_string());
        #[cfg(target_os = "linux")]
        let created = ironrdp_cliprdr_native::LinuxClipboard::new(proxy)
            .map(|inner| {
                let factory = inner.backend_factory();
                (Self { _inner: inner }, factory)
            })
            .map_err(|error| error.to_string());
        #[cfg(target_os = "macos")]
        let created = if objc2::MainThreadMarker::new().is_some() {
            ironrdp_cliprdr_native::MacClipboard::new(proxy)
                .map(|inner| {
                    let factory = inner.backend_factory();
                    (Self { inner }, factory)
                })
                .map_err(|error| error.to_string())
        } else {
            Err("the system clipboard is only reachable from the main thread".to_owned())
        };

        match created {
            Ok((native, factory)) => (Some(native), factory),
            Err(error) => {
                tracing::warn!(%error, "the system clipboard is not available; only the agent can use the remote clipboard");
                (None, Self::none())
            }
        }
    }

    /// The backend factory without a system clipboard: only the agent uses the remote one.
    pub fn none() -> Box<dyn CliprdrBackendFactory + Send> {
        ironrdp_cliprdr_native::StubClipboard::new().backend_factory()
    }

    /// Lets the platform clipboard do its work; call every frame. Returns how soon to call
    /// again.
    #[cfg(target_os = "macos")]
    pub fn poll(&mut self) -> Option<Duration> {
        self.inner.poll();
        Some(if self.inner.needs_poll() {
            Duration::from_millis(10)
        } else {
            Duration::from_millis(250)
        })
    }

    /// Lets the platform clipboard do its work; call every frame. Returns how soon to call
    /// again.
    #[cfg(not(target_os = "macos"))]
    pub fn poll(&mut self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_cliprdr_native::StubClipboard;

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl MessageSink for Recorder {
        fn send(&self, message: ClipboardMessage) -> bool {
            let text = match message {
                ClipboardMessage::SendInitiateCopy(formats) => format!(
                    "copy {:?}",
                    formats.iter().map(|f| f.id.value()).collect::<Vec<_>>()
                ),
                ClipboardMessage::SendFormatData(response) => match response.to_unicode_string() {
                    Ok(text) => format!("data {text}"),
                    Err(_) => "data error".to_owned(),
                },
                ClipboardMessage::SendInitiatePaste(format) => format!("paste {}", format.value()),
                other => format!("{other:?}"),
            };
            self.0.lock().unwrap().push(text);
            true
        }
    }

    fn setup() -> (Arc<ClipboardHub>, MuxBackend, Recorder) {
        let recorder = Recorder::default();
        let hub = ClipboardHub::new(recorder.clone());
        let native = StubClipboard::new()
            .backend_factory()
            .build_cliprdr_backend();
        let mut backend = MuxBackend::new(Arc::clone(&hub), native, true);
        backend.on_ready();
        (hub, backend, recorder)
    }

    fn sent(recorder: &Recorder) -> Vec<String> {
        std::mem::take(&mut recorder.0.lock().unwrap())
    }

    #[test]
    fn agent_text_is_offered_and_served() {
        let (hub, mut backend, recorder) = setup();
        hub.write("hello".into()).unwrap();
        assert_eq!(sent(&recorder), vec!["copy [13]"]);
        backend.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        assert_eq!(sent(&recorder), vec!["data hello"]);
    }

    #[test]
    fn local_copy_takes_the_clipboard_back() {
        let (hub, _backend, recorder) = setup();
        hub.write("agent".into()).unwrap();
        hub.native_proxy()
            .send_clipboard_message(ClipboardMessage::SendInitiateCopy(Vec::new()));
        sent(&recorder);
        assert!(hub.lock().agent_text.is_none());
    }

    #[tokio::test]
    async fn agent_reads_remote_text() {
        let (hub, mut backend, recorder) = setup();
        assert_eq!(hub.read().await, Err(ClipboardError::NoText));
        backend.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]);
        let reader = {
            let hub = Arc::clone(&hub);
            tokio::spawn(async move { hub.read().await })
        };
        while sent(&recorder).is_empty() {
            tokio::task::yield_now().await;
        }
        backend.on_format_data_response(FormatDataResponse::new_unicode_string("from remote"));
        assert_eq!(reader.await.unwrap(), Ok("from remote".to_owned()));
    }

    #[tokio::test]
    async fn a_cancelled_read_does_not_block_the_next_one() {
        let (hub, mut backend, recorder) = setup();
        backend.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]);
        let read = || {
            let hub = Arc::clone(&hub);
            tokio::spawn(async move { hub.read().await })
        };
        let first = read();
        while sent(&recorder).is_empty() {
            tokio::task::yield_now().await;
        }
        first.abort();
        let _ = first.await;
        assert!(hub.lock().agent_waiting.is_none());
        // The next read asks the remote again at once instead of waiting for the old answer.
        let second = read();
        tokio::time::timeout(Duration::from_secs(1), async {
            while sent(&recorder).is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the second read asks without waiting for the first one's answer");
        backend.on_format_data_response(FormatDataResponse::new_unicode_string("again"));
        assert_eq!(second.await.unwrap(), Ok("again".to_owned()));
    }

    #[test]
    fn without_a_system_clipboard_an_empty_list_opens_the_channel() {
        let (_hub, mut backend, recorder) = setup();
        backend.on_request_format_list();
        assert_eq!(sent(&recorder), vec!["copy []"]);
    }

    #[test]
    fn not_ready_until_the_channel_opens() {
        let recorder = Recorder::default();
        let hub = ClipboardHub::new(recorder);
        assert_eq!(hub.write("x".into()), Err(ClipboardError::NotReady));
    }
}
