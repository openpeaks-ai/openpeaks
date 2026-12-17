//! Minimal loopback OAuth callback listener (HTTP/1.1, GET only).
//!
//! Binds both loopback literals (`127.0.0.1` and `::1`) so a `localhost`
//! redirect lands on this listener regardless of address-family choice. Never
//! logs request targets, queries, codes or headers.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const STATIC_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>OpenPeaks Coach</title></head><body><h1>Return to OpenPeaks Coach</h1><p>You can close this window and return to the app.</p></body></html>";

/// Maximum bytes read for one loopback callback request head.
const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Per-connection read deadline so a stalled local client cannot block waiting.
const CONNECTION_READ_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct BoundCallback {
    v4: TcpListener,
    v6: Option<TcpListener>,
    pub(super) port: u16,
}

pub(super) enum BindError {
    InUse,
    Unavailable,
}

pub(super) enum CallbackOutcome {
    Code(String),
    Denied,
    /// A state-matching OAuth `error` other than `access_denied`.
    Error(String),
}

pub(super) enum WaitFailure {
    Cancelled,
    Timeout,
    Io,
}

/// Binds the loopback callback listeners before the browser is opened.
///
/// For an explicit port, `EADDRINUSE` on either loopback address is reported
/// as `InUse`. `::1` is skipped only when the host has no usable IPv6 loopback.
/// For port 0 (tests), the IPv4 listener picks a port and the IPv6 companion is
/// best-effort on that chosen port.
pub(super) async fn bind(port: u16) -> Result<BoundCallback, BindError> {
    let v4 = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
        Ok(listener) => listener,
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => return Err(BindError::InUse),
        Err(_) => return Err(BindError::Unavailable),
    };
    let actual_port = v4.local_addr().map(|addr| addr.port()).unwrap_or(port);
    let v6 = match TcpListener::bind((Ipv6Addr::LOCALHOST, actual_port)).await {
        Ok(listener) => Some(listener),
        Err(_) if port == 0 => None,
        Err(err) if is_ipv6_unavailable(&err) => None,
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => return Err(BindError::InUse),
        Err(_) => None,
    };
    Ok(BoundCallback {
        v4,
        v6,
        port: actual_port,
    })
}

fn is_ipv6_unavailable(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::AddrNotAvailable | io::ErrorKind::Unsupported
    )
}

impl BoundCallback {
    pub(super) async fn wait(
        &self,
        path: &str,
        expected_state: &str,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<CallbackOutcome, WaitFailure> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let (stream, _) = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(WaitFailure::Cancelled),
                _ = tokio::time::sleep_until(deadline) => return Err(WaitFailure::Timeout),
                accepted = accept_any(&self.v4, self.v6.as_ref()) => match accepted {
                    Ok(pair) => pair,
                    Err(_) => return Err(WaitFailure::Io),
                },
            };

            let handled = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(WaitFailure::Cancelled),
                _ = tokio::time::sleep_until(deadline) => return Err(WaitFailure::Timeout),
                result = tokio::time::timeout(
                    CONNECTION_READ_TIMEOUT,
                    handle_connection(stream, path, expected_state),
                ) => result,
            };

            match handled {
                Ok(Some(outcome)) => return Ok(outcome),
                Ok(None) | Err(_) => continue,
            }
        }
    }
}

async fn accept_any(
    v4: &TcpListener,
    v6: Option<&TcpListener>,
) -> io::Result<(TcpStream, std::net::SocketAddr)> {
    match v6 {
        Some(v6) => {
            tokio::select! {
                result = v4.accept() => result,
                result = v6.accept() => result,
            }
        }
        None => v4.accept().await,
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    expected_path: &str,
    expected_state: &str,
) -> Option<CallbackOutcome> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        if buf.len() > MAX_REQUEST_BYTES {
            return None;
        }
        match stream.read(&mut chunk).await {
            Ok(0) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return None,
        }
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let request_line = head.lines().next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();

    let (request_path, query) = match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    };

    if method != "GET" || request_path != expected_path {
        respond(&mut stream, 404, "Not Found").await;
        return None;
    }

    let mut state: Option<String> = None;
    let mut code: Option<String> = None;
    let mut error: Option<String> = None;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "state" if state.is_none() => state = Some(value.into_owned()),
            "code" if code.is_none() => code = Some(value.into_owned()),
            "error" if error.is_none() => error = Some(value.into_owned()),
            _ => {}
        }
    }

    if state.as_deref() != Some(expected_state) {
        respond(&mut stream, 200, "OK").await;
        return None;
    }

    if let Some(error) = error {
        respond(&mut stream, 200, "OK").await;
        return Some(if error == "access_denied" {
            CallbackOutcome::Denied
        } else {
            CallbackOutcome::Error(error)
        });
    }

    if let Some(code) = code.filter(|value| !value.is_empty()) {
        respond(&mut stream, 200, "OK").await;
        return Some(CallbackOutcome::Code(code));
    }

    respond(&mut stream, 400, "Bad Request").await;
    None
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    for index in 0..buf.len() {
        if buf[index..].starts_with(b"\r\n\r\n") {
            return Some(index);
        }
    }
    for index in 0..buf.len() {
        if buf[index..].starts_with(b"\n\n") {
            return Some(index);
        }
    }
    None
}

async fn respond(stream: &mut TcpStream, status: u16, reason: &str) {
    let body = STATIC_PAGE.as_bytes();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}
