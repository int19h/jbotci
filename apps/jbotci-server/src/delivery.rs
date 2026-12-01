//! Response deadlines remain active after Hyper takes ownership of a frame.
use axum::{
    body::{Body, Bytes, HttpBody},
    extract::{ConnectInfo, Extension},
    http::{Request, Response},
    middleware::Next,
    serve::{IncomingStream, Listener},
};
use bityzba::{invariant, requires};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use std::{
    future::Future,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::{Instant, Sleep},
};

/// The absolute operation deadline created at the HTTP boundary.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct OperationDeadline(pub(crate) Instant);

/// A route-only page served after the computed page failed.
///
/// The page is a degraded answer, in the same class as a coded refusal.
/// [`response_delivery`] gives it the error-delivery grace those refusals
/// already use. It is not a new policy value.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct DegradedRouteOnlyPage;

#[invariant(true)]
#[derive(Debug, Clone)]
pub(crate) struct Connection(Arc<Mutex<DeliveryState>>);

#[invariant(true)]
#[derive(Debug)]
struct DeliveryState {
    deadlines: Vec<Arc<Instant>>,
    timer: Option<Pin<Box<Sleep>>>,
    waker: Option<Waker>,
}

impl Connection {
    #[requires(true)]
    #[ensures(true)]
    fn new() -> Self {
        Self(Arc::new(Mutex::new(DeliveryState {
            deadlines: Vec::new(),
            timer: None,
            waker: None,
        })))
    }
    #[requires(true)]
    #[ensures(true)]
    fn register(&self, deadline: Instant) -> Arc<Registration> {
        let deadline = Arc::new(deadline);
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        state.deadlines.push(Arc::clone(&deadline));
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
        Arc::new(Registration {
            connection: self.clone(),
            deadline,
        })
    }
    #[requires(true)]
    #[ensures(true)]
    fn poll_deadline(&self, cx: &mut Context<'_>) -> io::Result<()> {
        let mut state = self.0.lock().unwrap_or_else(|error| error.into_inner());
        state.waker = Some(cx.waker().clone());
        let Some(deadline) = state.deadlines.iter().map(|value| **value).min() else {
            state.timer = None;
            return Ok(());
        };
        let timer = state
            .timer
            .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
        if timer.deadline() != deadline {
            timer.as_mut().reset(deadline);
        }
        if timer.as_mut().poll(cx).is_ready() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "response delivery deadline expired",
            ))
        } else {
            Ok(())
        }
    }
}

#[invariant(true)]
struct Registration {
    connection: Connection,
    deadline: Arc<Instant>,
}
impl Drop for Registration {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let mut state = self
            .connection
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state
            .deadlines
            .retain(|deadline| !Arc::ptr_eq(deadline, &self.deadline));
        if let Some(waker) = state.waker.take() {
            waker.wake();
        }
    }
}

#[invariant(true)]
pub(crate) struct DeadlineListener<L>(pub(crate) L);
#[invariant(true)]
pub(crate) struct DeadlineStream<S> {
    stream: S,
    connection: Connection,
}
impl<L: Listener> Listener for DeadlineListener<L> {
    type Io = DeadlineStream<L::Io>;
    type Addr = L::Addr;
    #[requires(true)]
    #[ensures(true)]
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, address) = Listener::accept(&mut self.0).await;
        (
            DeadlineStream {
                stream,
                connection: Connection::new(),
            },
            address,
        )
    }
    #[requires(true)]
    #[ensures(true)]
    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}
impl<L: Listener> axum::extract::connect_info::Connected<IncomingStream<'_, DeadlineListener<L>>>
    for Connection
{
    #[requires(true)]
    #[ensures(true)]
    fn connect_info(stream: IncomingStream<'_, DeadlineListener<L>>) -> Self {
        stream.io().connection.clone()
    }
}
impl<S: AsyncRead + Unpin> AsyncRead for DeadlineStream<S> {
    #[requires(true)]
    #[ensures(true)]
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.connection.poll_deadline(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for DeadlineStream<S> {
    #[requires(true)]
    #[ensures(true)]
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.connection.poll_deadline(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    // Hyper keeps body owners in its queue when the transport supports vectored writes.
    // Its flattened path copies those bytes and releases their owners before delivery.
    #[requires(true)]
    #[ensures(true)]
    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
    #[requires(true)]
    #[ensures(true)]
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffers: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.connection.poll_deadline(cx)?;
        Pin::new(&mut self.stream).poll_write_vectored(cx, buffers)
    }
    #[requires(true)]
    #[ensures(true)]
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.connection.poll_deadline(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    #[requires(true)]
    #[ensures(true)]
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[invariant(true)]
struct DeliveredBytes {
    bytes: Bytes,
    _registration: Arc<Registration>,
}
impl AsRef<[u8]> for DeliveredBytes {
    #[requires(true)]
    #[ensures(ret.len() == self.bytes.len())]
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
#[invariant(true)]
struct DeliveryBody {
    inner: Body,
    registration: Arc<Registration>,
}
impl HttpBody for DeliveryBody {
    type Data = Bytes;
    type Error = axum::Error;
    #[requires(true)]
    #[ensures(true)]
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        let registration = Arc::clone(&self.registration);
        Pin::new(&mut self.inner).poll_frame(cx).map(|frame| {
            frame.map(|frame| {
                frame.map(|frame| {
                    frame.map_data(|bytes| {
                        Bytes::from_owner(DeliveredBytes {
                            bytes,
                            _registration: registration,
                        })
                    })
                })
            })
        })
    }
    #[requires(true)]
    #[ensures(true)]
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    #[requires(true)]
    #[ensures(true)]
    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

/// A connection deadline closes the transport and releases retained frame owners.
/// This also closes other streams on an HTTP/2 connection with an expired response.
#[requires(true)]
#[ensures(true)]
pub(crate) async fn enforce(
    Extension(state): Extension<Arc<crate::AppState>>,
    mut request: Request<Body>,
    next: Next,
) -> Response<Body> {
    let connection = request
        .extensions()
        .get::<ConnectInfo<Connection>>()
        .map(|info| info.0.clone());
    let path = request.uri().path();
    let health = path == "/api/health"
        || crate::strip_base_path(path, &state.base_path).as_deref() == Some("/api/health");
    let bounded_api = crate::is_api_request_path(path, &state.base_path) && !health;
    let Some(deadline) = Instant::now().checked_add(state.tool_services.execution.policy.deadline)
    else {
        return crate::execution::work_error_response(crate::work::WorkError::Panicked {
            lane: crate::work::WorkLane::Compute,
        });
    };
    request.extensions_mut().insert(OperationDeadline(deadline));
    let response = next.run(request).await;
    let response = if bounded_api {
        limit_api_response(
            response,
            jbotci_output::budget::ByteLimit::new(
                state.tool_services.execution.policy.response_bytes,
            )
            .expect("validated response limit"),
            deadline,
        )
        .await
    } else {
        response
    };
    let (response, deadline) = response_delivery(
        response,
        deadline,
        state.tool_services.execution.policy.error_delivery,
    );
    let Some(connection) = connection else {
        return response;
    };
    let (parts, inner) = response.into_parts();
    Response::from_parts(
        parts,
        Body::new(DeliveryBody {
            inner,
            registration: connection.register(deadline),
        }),
    )
}

/// A coded refusal, or a degraded route-only page, can use time after the
/// operation deadline. Both use the existing error-delivery grace.
#[requires(true)]
#[ensures(true)]
fn uses_error_delivery_grace(response: &Response<Body>) -> bool {
    use crate::error::ServerErrorCode;
    matches!(
        response.extensions().get::<ServerErrorCode>(),
        Some(ServerErrorCode::Busy | ServerErrorCode::Deadline)
    ) || response
        .extensions()
        .get::<DegradedRouteOnlyPage>()
        .is_some()
}

#[requires(true)]
#[ensures(true)]
fn response_delivery(
    mut response: Response<Body>,
    operation_deadline: Instant,
    error_delivery: std::time::Duration,
) -> (Response<Body>, Instant) {
    if !uses_error_delivery_grace(&response) && Instant::now() >= operation_deadline {
        response = crate::execution::work_error_response(crate::work::WorkError::TimedOut {
            lane: crate::work::WorkLane::Compute,
        });
    }
    let deadline = if uses_error_delivery_grace(&response) {
        operation_deadline
            .checked_add(error_delivery)
            .unwrap_or(operation_deadline)
    } else {
        operation_deadline
    };
    (response, deadline)
}

/// Collect bounded frames before sending headers. Frame owners retain admission.
/// Framework rejections use this bound even when no operation encoder ran.
#[requires(true)]
#[ensures(true)]
async fn limit_api_response(
    response: Response<Body>,
    limit: jbotci_output::budget::ByteLimit,
    deadline: Instant,
) -> Response<Body> {
    use crate::{
        error::ServerErrorCode,
        work::{WorkError, WorkLane},
    };
    if response.extensions().get::<ServerErrorCode>().is_some() {
        return response;
    }
    if Instant::now() >= deadline {
        return crate::execution::work_error_response(WorkError::TimedOut {
            lane: WorkLane::Compute,
        });
    }
    let (parts, body) = response.into_parts();
    // The clock is read after the collection returns.
    // A body at the deadline or later is a timeout.
    // A length error keeps its own response.
    // Any other body error keeps its own response.
    match tokio::time::timeout_at(deadline, Limited::new(body, limit.get()).collect()).await {
        Ok(Ok(body)) if Instant::now() < deadline => Response::from_parts(parts, Body::new(body)),
        Ok(Ok(_body)) => crate::execution::work_error_response(WorkError::TimedOut {
            lane: WorkLane::Compute,
        }),
        Ok(Err(error)) if error.is::<LengthLimitError>() => {
            crate::execution::work_error_response(WorkError::OutputLimit)
        }
        Ok(Err(error)) => {
            eprintln!("API response body failed: {error}");
            crate::execution::work_error_response(WorkError::Panicked {
                lane: WorkLane::Compute,
            })
        }
        Err(_) => crate::execution::work_error_response(WorkError::TimedOut {
            lane: WorkLane::Compute,
        }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::SocketAddr;
    use tokio::net::{TcpListener, TcpStream};
    #[invariant(true)]
    struct BlockedWrite {
        stream: tokio::io::DuplexStream,
        buffered: Arc<tokio::sync::Notify>,
    }
    const OWNED_BODY_PROBE: &[u8] = b"retained-response-owner";
    impl AsyncRead for BlockedWrite {
        #[requires(true)]
        #[ensures(true)]
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buffer: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut self.stream).poll_read(cx, buffer)
        }
    }
    impl AsyncWrite for BlockedWrite {
        #[requires(true)]
        #[ensures(true)]
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            if bytes
                .windows(OWNED_BODY_PROBE.len())
                .any(|window| window == OWNED_BODY_PROBE)
            {
                self.buffered.notify_one();
            }
            Poll::Pending
        }
        #[requires(true)]
        #[ensures(true)]
        fn is_write_vectored(&self) -> bool {
            self.stream.is_write_vectored()
        }
        #[requires(true)]
        #[ensures(true)]
        fn poll_write_vectored(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buffers: &[io::IoSlice<'_>],
        ) -> Poll<io::Result<usize>> {
            if buffers.iter().any(|bytes| {
                bytes
                    .windows(OWNED_BODY_PROBE.len())
                    .any(|window| window == OWNED_BODY_PROBE)
            }) {
                self.buffered.notify_one();
            }
            Poll::Pending
        }
        #[requires(true)]
        #[ensures(true)]
        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }
        #[requires(true)]
        #[ensures(true)]
        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
    #[invariant(true)]
    struct OneConnection(Option<BlockedWrite>);
    impl Listener for OneConnection {
        type Io = BlockedWrite;
        type Addr = SocketAddr;
        #[requires(true)]
        #[ensures(true)]
        async fn accept(&mut self) -> (Self::Io, Self::Addr) {
            match self.0.take() {
                Some(stream) => (stream, "127.0.0.1:0".parse().unwrap()),
                None => std::future::pending().await,
            }
        }
        #[requires(true)]
        #[ensures(true)]
        fn local_addr(&self) -> io::Result<Self::Addr> {
            Ok("127.0.0.1:0".parse().unwrap())
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn hyper_retains_admission_while_socket_output_is_blocked() {
        use tokio::io::AsyncWriteExt;
        let execution = crate::execution::ServerExecution::new(crate::ServerPolicy::default());
        let context = execution.admit(None).await.unwrap();
        let response = Arc::new(Mutex::new(Some(context)));
        let failures = crate::stub_failure::StubFailures::new();
        let app = axum::Router::new()
            .route(
                "/",
                axum::routing::get(move |ConnectInfo(connection): ConnectInfo<Connection>| {
                    let context = response.lock().unwrap().take().unwrap();
                    async move {
                        let deadline = context.deadline;
                        Response::new(Body::new(DeliveryBody {
                            inner: crate::execution::owned_body(
                                OWNED_BODY_PROBE.to_vec(),
                                Some(context),
                            ),
                            registration: connection.register(deadline),
                        }))
                    }
                }),
            )
            .layer(tower_http::catch_panic::CatchPanicLayer::custom(
                failures.on_panic(),
            ));
        let buffered = Arc::new(tokio::sync::Notify::new());
        let (mut client, stream) = tokio::io::duplex(128);
        let stream = BlockedWrite {
            stream,
            buffered: Arc::clone(&buffered),
        };
        // Use the same deadline stream as the production listener, with deterministic backpressure.
        let listener = OneConnection(Some(stream));
        let server = tokio::spawn(async move {
            let _ = axum::serve(
                DeadlineListener(listener),
                app.into_make_service_with_connect_info::<Connection>(),
            )
            .await;
        });
        let write_result = client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await;
        if write_result.is_ok() {
            buffered.notified().await;
            assert_eq!(execution.governor.snapshot().compute_active, 1);
            tokio::time::advance(execution.policy.deadline).await;
            for _ in 0..100 {
                if execution.governor.snapshot().compute_active == 0 {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert_eq!(execution.governor.snapshot().compute_active, 0);
        }
        finish_probe_server(server, &failures).await;
        write_result.expect("the probe client writes");
    }

    /// The text of a probe time limit.
    /// The text is the sentence for that operation.
    #[requires(!sentence.is_empty())]
    #[ensures(ret.kind() == io::ErrorKind::TimedOut)]
    fn probe_deadline_error(sentence: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::TimedOut, sentence)
    }

    /// True after the absolute deadline.
    /// The same deadline is used for every retry.
    #[requires(true)]
    #[ensures(true)]
    fn past_probe_deadline(deadline: Instant) -> bool {
        Instant::now() >= deadline
    }

    /// Run one async probe I/O call within an absolute deadline.
    /// A result first observed at the deadline or later is a timeout.
    #[requires(!timeout_message.is_empty())]
    #[ensures(true)]
    async fn within_probe_deadline<T, Fut>(
        deadline: Instant,
        timeout_message: &'static str,
        future: Fut,
    ) -> io::Result<T>
    where
        Fut: Future<Output = io::Result<T>>,
    {
        if past_probe_deadline(deadline) {
            return Err(probe_deadline_error(timeout_message));
        }
        match tokio::time::timeout_at(deadline, future).await {
            Err(_) => Err(probe_deadline_error(timeout_message)),
            Ok(result) => {
                if past_probe_deadline(deadline) {
                    Err(probe_deadline_error(timeout_message))
                } else {
                    result
                }
            }
        }
    }

    /// Write every byte.
    /// Each attempt uses the same absolute deadline.
    /// An interrupt leaves the byte offset unchanged.
    /// A result at the deadline or later is a timeout.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn write_keeping_offset(
        stream: &mut (impl AsyncWrite + Unpin),
        bytes: &[u8],
        deadline: Instant,
    ) -> io::Result<()> {
        use std::ops::ControlFlow;
        use tokio::io::AsyncWriteExt;
        let mut offset = 0;
        while offset < bytes.len() {
            let result = within_probe_deadline(
                deadline,
                "the socket write reached its time limit",
                stream.write(&bytes[offset..]),
            )
            .await;
            if let ControlFlow::Break(outcome) = xtask_common::stub_io::step_write_offset(
                &mut offset,
                bytes.len(),
                result,
                |_| ControlFlow::Continue(()),
                || {
                    Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "the socket write returned no bytes",
                    ))
                },
                |error| ControlFlow::Break(Err(error)),
            ) {
                return outcome;
            }
        }
        Ok(())
    }

    /// Read until the socket closes.
    /// Each attempt uses the same absolute deadline.
    /// An interrupt keeps the bytes already read.
    /// A result at the deadline or later is a timeout.
    #[requires(true)]
    #[ensures(true)]
    async fn read_keeping_bytes(
        stream: &mut (impl AsyncRead + Unpin),
        bytes: &mut Vec<u8>,
        deadline: Instant,
    ) -> io::Result<()> {
        use std::ops::ControlFlow;
        use tokio::io::AsyncReadExt;
        let mut buf = [0_u8; 1024];
        loop {
            let result = within_probe_deadline(
                deadline,
                "the socket read reached its time limit",
                stream.read(&mut buf),
            )
            .await;
            if let ControlFlow::Break(outcome) = xtask_common::stub_io::step_read_bytes(
                bytes,
                &buf,
                result,
                |_| ControlFlow::Continue(()),
                |_| Ok(()),
                |error| ControlFlow::Break(Err(error)),
            ) {
                return outcome;
            }
        }
    }

    /// Read until a full CRLF-terminated status line arrives or the socket closes.
    /// Each attempt uses the same absolute deadline.
    /// An interrupt keeps the bytes already read.
    /// A result at the deadline or later is a timeout.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn read_status_line_keeping_bytes(
        stream: &mut (impl AsyncRead + Unpin),
        bytes: &mut Vec<u8>,
        deadline: Instant,
    ) -> io::Result<()> {
        use std::ops::ControlFlow;
        use tokio::io::AsyncReadExt;
        let mut buf = [0_u8; 1024];
        loop {
            if bytes.windows(2).any(|window| window == b"\r\n") {
                return Ok(());
            }
            let result = within_probe_deadline(
                deadline,
                "the socket read reached its time limit",
                stream.read(&mut buf),
            )
            .await;
            if let ControlFlow::Break(outcome) = xtask_common::stub_io::step_read_bytes(
                bytes,
                &buf,
                result,
                |bytes| {
                    if bytes.windows(2).any(|window| window == b"\r\n") {
                        ControlFlow::Break(Ok(()))
                    } else {
                        ControlFlow::Continue(())
                    }
                },
                |_| Ok(()),
                |error| ControlFlow::Break(Err(error)),
            ) {
                return outcome;
            }
        }
    }

    /// Accept one connection.
    /// Each attempt uses the same absolute deadline.
    /// An interrupt returns to this loop.
    /// A result at the deadline or later is a timeout.
    #[requires(true)]
    #[ensures(true)]
    async fn accept_within_limit<T, F, Fut>(mut accept: F, deadline: Instant) -> io::Result<T>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = io::Result<T>>,
    {
        loop {
            match within_probe_deadline(
                deadline,
                "the direct accept reached its time limit",
                accept(),
            )
            .await
            {
                Ok(value) => return Ok(value),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Abort a probe server task, await it, and report any recorded handler failures.
    #[requires(true)]
    #[ensures(true)]
    async fn finish_probe_server(
        task: tokio::task::JoinHandle<()>,
        failures: &crate::stub_failure::StubFailures,
    ) {
        crate::stub_failure::shutdown_stub_server(task, "the delivery probe server").await;
        failures.report();
    }

    #[requires(true)]
    #[ensures(true)]
    fn local_client_response(late_normal: bool) -> String {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };

        block_on_hang_guard(paused_runtime(), async {
            let operation_deadline = std::time::Duration::from_secs(20);
            let policy = crate::ServerPolicy::default().with_data(bityzba::data! {
                deadline: operation_deadline,
                error_delivery: std::time::Duration::from_secs(1),
            });
            let failures = crate::stub_failure::StubFailures::new();
            let state = Arc::new(crate::AppState::new(
                crate::ServerConfig::new(
                    "127.0.0.1:0".parse().unwrap(),
                    "/",
                    std::path::PathBuf::new(),
                ),
                crate::production_page_meta_builder,
                policy,
            ));
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let started_tx = Arc::new(Mutex::new(Some(started_tx)));
            let async_release = Arc::new(tokio::sync::Notify::new());
            let (blocking_release_tx, blocking_release_rx) = std::sync::mpsc::channel();
            let blocking_release_rx = Arc::new(Mutex::new(Some(blocking_release_rx)));

            let handler_started = Arc::clone(&started_tx);
            let handler_async_release = Arc::clone(&async_release);
            let handler_blocking_release = Arc::clone(&blocking_release_rx);
            let app = axum::Router::new()
                .route(
                    "/api/probe",
                    axum::routing::get(
                        move |Extension(state): Extension<Arc<crate::AppState>>,
                              Extension(deadline): Extension<OperationDeadline>| {
                            let started_tx = Arc::clone(&handler_started);
                            let async_release = Arc::clone(&handler_async_release);
                            let blocking_release = Arc::clone(&handler_blocking_release);
                            async move {
                                if late_normal {
                                    if let Some(tx) = started_tx.lock().unwrap().take() {
                                        let _ = tx.send(());
                                    }
                                    async_release.notified().await;
                                    Response::new(Body::from("LATE NORMAL RESULT"))
                                } else {
                                    let context = state
                                        .tool_services
                                        .execution
                                        .admit(Some(deadline.0))
                                        .await
                                        .unwrap();
                                    let started = started_tx.lock().unwrap().take().unwrap();
                                    let release = blocking_release.lock().unwrap().take().unwrap();
                                    match context
                                        .run(move || {
                                            let _ = started.send(());
                                            let _ = release.recv();
                                            "LATE NORMAL RESULT"
                                        })
                                        .await
                                    {
                                        Ok(text) => Response::new(Body::from(text)),
                                        Err(error) => crate::execution::work_error_response(error),
                                    }
                                }
                            }
                        },
                    ),
                )
                .layer(axum::middleware::from_fn(enforce))
                .layer(Extension(state))
                .layer(tower_http::catch_panic::CatchPanicLayer::custom(
                    failures.on_panic(),
                ));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let _ = axum::serve(
                    DeadlineListener(listener),
                    app.into_make_service_with_connect_info::<Connection>(),
                )
                .await;
            });
            let client_task = tokio::spawn(async move {
                let mut client = TcpStream::connect(address).await?;
                let far = Instant::now() + std::time::Duration::from_secs(3600);
                write_keeping_offset(
                    &mut client,
                    b"GET /api/probe HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                    far,
                )
                .await?;
                let mut bytes = Vec::new();
                read_keeping_bytes(&mut client, &mut bytes, far).await?;
                io::Result::Ok(bytes)
            });

            wait_for_worker(started_rx)
                .await
                .expect("the probe handler started");
            tokio::time::advance(operation_deadline).await;
            if late_normal {
                async_release.notify_one();
            }
            let client_result = wait_for_worker(client_task)
                .await
                .expect("the probe client task finished");
            if !late_normal {
                let _ = blocking_release_tx.send(());
                drain_blocking_thread().await;
            }
            finish_probe_server(server, &failures).await;
            let bytes = client_result.expect("the probe client finishes");
            String::from_utf8(bytes).unwrap()
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn local_client_receives_the_coded_timeout_after_the_operation_deadline() {
        let response = local_client_response(false);
        assert!(response.starts_with("HTTP/1.1 504"), "{response}");
        assert!(response.contains("x-jbotci-error: work_deadline_exceeded"));
        assert!(response.contains(crate::error::ServerErrorCode::Deadline.message()));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn error_delivery_window_never_delivers_a_late_normal_result() {
        let response = local_client_response(true);
        assert!(response.starts_with("HTTP/1.1 504"), "{response}");
        assert!(response.contains("x-jbotci-error: work_deadline_exceeded"));
        assert!(!response.contains("LATE NORMAL RESULT"));
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn refusal_window_is_anchored_and_does_not_extend_success_delivery() {
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        let window = std::time::Duration::from_secs(1);
        let (_, normal_deadline) =
            response_delivery(Response::new(Body::from("normal")), deadline, window);
        assert_eq!(normal_deadline, deadline);
        tokio::time::advance(std::time::Duration::from_secs(20)).await;
        let (_, refusal_deadline) = response_delivery(
            crate::execution::work_error_response(crate::work::WorkError::Overloaded {
                lane: crate::work::WorkLane::Compute,
            }),
            deadline,
            window,
        );
        assert_eq!(refusal_deadline, deadline + window);
        tokio::time::advance(window).await;
        let (_, expired_deadline) = response_delivery(
            crate::execution::work_error_response(crate::work::WorkError::TimedOut {
                lane: crate::work::WorkLane::Compute,
            }),
            deadline,
            window,
        );
        assert_eq!(expired_deadline, refusal_deadline);
        assert!(expired_deadline <= Instant::now());
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn yielded_frames_retain_the_deadline_until_transport_releases_them() {
        let connection = Connection::new();
        let registration = connection.register(Instant::now() + std::time::Duration::from_secs(20));
        let mut body = DeliveryBody {
            inner: Body::from("bounded response"),
            registration,
        };
        let frame = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx))
            .await
            .unwrap()
            .unwrap();
        drop(body);
        assert_eq!(connection.0.lock().unwrap().deadlines.len(), 1);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(connection.poll_deadline(&mut cx).is_ok());
        tokio::time::advance(std::time::Duration::from_secs(20)).await;
        assert_eq!(
            connection.poll_deadline(&mut cx).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        drop(frame);
        assert!(connection.0.lock().unwrap().deadlines.is_empty());
        assert!(connection.poll_deadline(&mut cx).is_ok());
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_expired_response_stops_socket_writes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let connect = TcpStream::connect(listener.local_addr().unwrap());
        let accept_deadline = Instant::now() + std::time::Duration::from_secs(2);
        let accept = accept_within_limit(|| listener.accept(), accept_deadline);
        let (client, server) = tokio::join!(connect, accept);
        let _client = client.unwrap();
        let (stream, _) = server.unwrap();
        let connection = Connection::new();
        let _registration =
            connection.register(Instant::now() + std::time::Duration::from_secs(20));
        let mut stream = DeadlineStream { stream, connection };
        tokio::time::advance(std::time::Duration::from_secs(20)).await;
        let error = write_keeping_offset(
            &mut stream,
            b"small local probe",
            Instant::now() + std::time::Duration::from_secs(5),
        )
        .await
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    /// One scripted socket step.
    #[derive(Clone, Copy)]
    #[invariant(true)]
    enum ProbeStep {
        Interrupt,
        Byte,
        End,
    }

    /// A socket that follows a write script.
    #[invariant(true)]
    struct ScriptedProbeWrite {
        steps: Vec<ProbeStep>,
        cursor: usize,
        written: Vec<u8>,
    }

    impl AsyncWrite for ScriptedProbeWrite {
        #[requires(true)]
        #[ensures(true)]
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            let step = self.steps[self.cursor];
            self.cursor += 1;
            match step {
                ProbeStep::Interrupt => Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "injected interrupt",
                ))),
                ProbeStep::Byte => {
                    let count = 1.min(bytes.len());
                    self.written.extend_from_slice(&bytes[..count]);
                    Poll::Ready(Ok(count))
                }
                ProbeStep::End => Poll::Ready(Ok(0)),
            }
        }

        #[requires(true)]
        #[ensures(true)]
        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        #[requires(true)]
        #[ensures(true)]
        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// A socket that follows a read script.
    #[invariant(true)]
    struct ScriptedProbeRead {
        parts: Vec<&'static [u8]>,
        cursor: usize,
        interrupt_next: bool,
    }

    impl AsyncRead for ScriptedProbeRead {
        #[requires(true)]
        #[ensures(true)]
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buffer: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.interrupt_next {
                self.interrupt_next = false;
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "injected interrupt",
                )));
            }
            if self.cursor >= self.parts.len() {
                return Poll::Ready(Ok(()));
            }
            let part = self.parts[self.cursor];
            self.cursor += 1;
            buffer.put_slice(part);
            self.interrupt_next = true;
            Poll::Ready(Ok(()))
        }
    }

    /// A write that stores one byte and then stays pending.
    /// The shared buffer keeps that byte.
    #[invariant(true)]
    struct PendingAfterByte {
        written: Arc<Mutex<Vec<u8>>>,
    }

    impl AsyncWrite for PendingAfterByte {
        #[requires(true)]
        #[ensures(true)]
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            let written = &mut *self.written.lock().expect("the probe write buffer is open");
            if !written.is_empty() {
                return Poll::Pending;
            }
            if bytes.is_empty() {
                return Poll::Ready(Ok(0));
            }
            written.push(bytes[0]);
            Poll::Ready(Ok(1))
        }

        #[requires(true)]
        #[ensures(true)]
        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        #[requires(true)]
        #[ensures(true)]
        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    /// A read that returns its bytes and then stays pending.
    #[invariant(true)]
    struct PendingAfterRead {
        started: Arc<std::sync::atomic::AtomicBool>,
        sent: bool,
    }

    impl AsyncRead for PendingAfterRead {
        #[requires(true)]
        #[ensures(true)]
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buffer: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.sent {
                return Poll::Pending;
            }
            self.sent = true;
            self.started
                .store(true, std::sync::atomic::Ordering::Relaxed);
            buffer.put_slice(b"ab");
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn probe_write_keeps_the_offset_across_interrupts() {
        let mut writer = ScriptedProbeWrite {
            steps: vec![
                ProbeStep::Interrupt,
                ProbeStep::Byte,
                ProbeStep::Interrupt,
                ProbeStep::Byte,
                ProbeStep::Byte,
            ],
            cursor: 0,
            written: Vec::new(),
        };
        write_keeping_offset(
            &mut writer,
            b"abc",
            Instant::now() + std::time::Duration::from_secs(1),
        )
        .await
        .expect("the probe write finishes");
        assert_eq!(writer.written, b"abc");
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn probe_read_keeps_bytes_across_interrupts() {
        let mut reader = ScriptedProbeRead {
            parts: vec![b"ab", b"cd"],
            cursor: 0,
            interrupt_next: true,
        };
        let mut bytes = Vec::new();
        read_keeping_bytes(
            &mut reader,
            &mut bytes,
            Instant::now() + std::time::Duration::from_secs(1),
        )
        .await
        .expect("the probe read finishes");
        assert_eq!(bytes, b"abcd");
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn probe_status_line_read_keeps_bytes_across_partial_reads_and_interrupts() {
        let mut reader = ScriptedProbeRead {
            parts: vec![b"HTTP/1.1 ", b"500 Internal", b"\r\nX-Ignored: 1\r\n\r\n"],
            cursor: 0,
            interrupt_next: true,
        };
        let mut bytes = Vec::new();
        read_status_line_keeping_bytes(
            &mut reader,
            &mut bytes,
            Instant::now() + std::time::Duration::from_secs(1),
        )
        .await
        .expect("the status line read finishes");
        let text = String::from_utf8(bytes).expect("utf8");
        assert_eq!(text.split("\r\n").next(), Some("HTTP/1.1 500 Internal"));
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn direct_accept_retries_an_interrupt_within_its_time_limit() {
        let mut calls = 0_u32;
        let deadline = Instant::now() + std::time::Duration::from_millis(100);
        let result = accept_within_limit(
            || {
                calls += 1;
                let call = calls;
                async move {
                    if call == 1 {
                        Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "injected interrupt",
                        ))
                    } else {
                        Ok(7_u8)
                    }
                }
            },
            deadline,
        )
        .await;
        assert_eq!(result.expect("the accept retries"), 7);
        assert_eq!(calls, 2);
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn direct_accept_stops_at_its_time_limit() {
        let deadline = Instant::now() + std::time::Duration::from_millis(100);
        let mut calls = 0_u32;
        let result = accept_within_limit(
            || {
                calls += 1;
                async {
                    tokio::time::advance(std::time::Duration::from_millis(60)).await;
                    Err::<(), _>(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "injected interrupt",
                    ))
                }
            },
            deadline,
        )
        .await;
        let error = result.expect_err("the accept reaches the time limit");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(calls < 5, "calls={calls}");
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn probe_write_times_out_while_the_write_is_pending() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&written);
        let deadline = Instant::now() + std::time::Duration::from_millis(100);
        let task = tokio::spawn(async move {
            let mut writer = PendingAfterByte { written: record };
            write_keeping_offset(&mut writer, b"ab", deadline).await
        });
        for _ in 0..100 {
            if !written
                .lock()
                .expect("the probe write buffer is open")
                .is_empty()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            written
                .lock()
                .expect("the probe write buffer is open")
                .as_slice(),
            b"a"
        );
        tokio::time::advance(std::time::Duration::from_millis(100)).await;
        let error = task
            .await
            .expect("the probe write task finishes")
            .expect_err("the pending write reaches the time limit");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(
            written
                .lock()
                .expect("the probe write buffer is open")
                .as_slice(),
            b"a"
        );
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn probe_read_times_out_while_the_read_is_pending() {
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&started);
        let deadline = Instant::now() + std::time::Duration::from_millis(100);
        let task = tokio::spawn(async move {
            let mut reader = PendingAfterRead {
                started: flag,
                sent: false,
            };
            let mut bytes = Vec::new();
            let result = read_keeping_bytes(&mut reader, &mut bytes, deadline).await;
            (result, bytes)
        });
        for _ in 0..100 {
            if started.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            started.load(std::sync::atomic::Ordering::Relaxed),
            "the probe read started"
        );
        tokio::time::advance(std::time::Duration::from_millis(100)).await;
        let (result, bytes) = task.await.expect("the probe read task finishes");
        let error = result.expect_err("the pending read reaches the time limit");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(bytes, b"ab");
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn direct_accept_times_out_while_the_accept_is_pending() {
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&started);
        let deadline = Instant::now() + std::time::Duration::from_millis(100);
        let task = tokio::spawn(async move {
            accept_within_limit(
                || {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    std::future::pending::<io::Result<u8>>()
                },
                deadline,
            )
            .await
        });
        for _ in 0..100 {
            if started.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            started.load(std::sync::atomic::Ordering::Relaxed),
            "the accept started"
        );
        tokio::time::advance(std::time::Duration::from_millis(100)).await;
        let error = task
            .await
            .expect("the accept task finishes")
            .expect_err("the pending accept reaches the time limit");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn delivery_server_cancellation_is_normal() {
        let task = tokio::spawn(std::future::pending::<()>());
        finish_probe_server(task, &crate::stub_failure::StubFailures::new()).await;
    }

    #[tokio::test]
    #[should_panic(expected = "delivery server sentinel")]
    #[requires(true)]
    #[ensures(true)]
    async fn delivery_server_panic_is_a_failure() {
        let task = tokio::spawn(async { panic!("delivery server sentinel") });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        finish_probe_server(task, &crate::stub_failure::StubFailures::new()).await;
    }

    #[tokio::test(flavor = "current_thread")]
    #[should_panic(expected = "delivery server sentinel")]
    #[requires(true)]
    #[ensures(true)]
    async fn delivery_server_teardown_awaits_a_running_task() {
        let task = tokio::spawn(async {
            tokio::task::yield_now().await;
            panic!("delivery server sentinel");
        });
        tokio::task::yield_now().await;
        assert!(!task.is_finished(), "the server task is still running");
        crate::stub_failure::await_stub_server(task, "the delivery probe server").await;
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn api_body_limits_count_utf8_and_keep_the_reserved_error_complete() {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let response = limit_api_response(
            Response::new(Body::from("é\n")),
            jbotci_output::budget::ByteLimit::new(3).unwrap(),
            deadline,
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 64)
                .await
                .unwrap(),
            "é\n"
        );
        let response = limit_api_response(
            Response::new(Body::from("é\n")),
            jbotci_output::budget::ByteLimit::new(2).unwrap(),
            deadline,
        )
        .await;
        assert_eq!(
            response.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            response.headers()["x-jbotci-error"],
            "output_limit_exceeded"
        );
        let response = limit_api_response(
            response,
            jbotci_output::budget::ByteLimit::new(1).unwrap(),
            deadline,
        )
        .await;
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap(),
            crate::error::ServerErrorCode::OutputLimit.message()
        );
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn api_collection_preserves_the_admission_owner_across_several_frames() {
        let policy = crate::ServerPolicy::default().with_data(bityzba::data! { response_bytes: 4 });
        let execution = crate::execution::ServerExecution::new(policy);
        let context = execution.admit(None).await.unwrap();
        let deadline = context.deadline;
        let mut original = crate::execution::owned_body(b"body".to_vec(), Some(context));
        let mut bytes = std::future::poll_fn(|cx| Pin::new(&mut original).poll_frame(cx))
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap();
        drop(original);
        let (sender, receiver) =
            futures_channel::mpsc::unbounded::<Result<Bytes, std::convert::Infallible>>();
        sender.unbounded_send(Ok(bytes.split_to(2))).unwrap();
        sender.unbounded_send(Ok(bytes)).unwrap();
        drop(sender);
        let response = limit_api_response(
            Response::new(Body::from_stream(receiver)),
            jbotci_output::budget::ByteLimit::new(4).unwrap(),
            deadline,
        )
        .await;
        assert_eq!(execution.governor.snapshot().compute_active, 1);
        let mut body = response.into_body();
        let frame = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx))
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap();
        drop(body);
        assert_eq!(execution.governor.snapshot().compute_active, 1);
        drop(frame);
        assert_eq!(execution.governor.snapshot().compute_active, 0);
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn stalled_api_bodies_expire_before_headers_and_release_the_source() {
        let (sender, receiver) =
            futures_channel::mpsc::unbounded::<Result<Bytes, std::convert::Infallible>>();
        let response = limit_api_response(
            Response::new(Body::from_stream(receiver)),
            jbotci_output::budget::ByteLimit::new(128).unwrap(),
            Instant::now() + std::time::Duration::from_secs(1),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(
            response.headers()["x-jbotci-error"],
            "work_deadline_exceeded"
        );
        assert!(sender.is_closed());
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn api_collection_rejects_a_body_after_the_deadline() {
        // The collection starts inside the limit.
        // The body becomes ready after the limit.
        // That body is a timeout.
        use std::future::Future;

        let limit = std::time::Duration::from_secs(1);
        let (sender, receiver) =
            futures_channel::mpsc::unbounded::<Result<Bytes, std::convert::Infallible>>();
        let mut response = Box::pin(limit_api_response(
            Response::new(Body::from_stream(receiver)),
            jbotci_output::budget::ByteLimit::new(128).unwrap(),
            Instant::now() + limit,
        ));
        std::future::poll_fn(|cx| {
            assert!(response.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        sender
            .unbounded_send(Ok(Bytes::from_static(b"late")))
            .unwrap();
        drop(sender);
        tokio::time::advance(limit).await;
        let response = response.await;
        assert_eq!(response.status(), axum::http::StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(
            response.headers()["x-jbotci-error"],
            "work_deadline_exceeded"
        );
    }
}
