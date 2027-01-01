//! What carries WhatsApp's bytes: one WebSocket, and its files over HTTPS, both by the account's own proxy when it has one.
use super::made_up;
use crate::http::{Body, Method, Socket, Trouble, Way, piece};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt, TryStreamExt, stream::{SplitSink, try_unfold}};
use std::{collections::HashMap, io, sync::Arc, time::Duration};
use tokio::{sync::{Mutex, Notify}, time::timeout};
use tokio_tungstenite::tungstenite::Message;
use whatsapp_rust::{async_channel, async_trait, wacore::{net::{AsyncStreamingHttpResponse, DisconnectReason, HttpClient, HttpError, HttpRequest, HttpResponse, Transport, TransportError, TransportEvent, TransportFactory, WHATSAPP_WEB_ORIGIN, WHATSAPP_WEB_WS_URLS}, runtime::BoxFuture}};

#[derive(Clone)]
pub struct Pipe(pub Way);

const WAIT: Duration = Duration::from_secs(20);
/// The biggest file: what WhatsApp lets a phone send as a video is 64 MB.
const FILE: usize = 70 << 20;

/// One connection. What comes in on it goes to whoever asked for it until it is let go of.
struct Open { out: Mutex<Option<SplitSink<Socket, Message>>>, over: Arc<Notify> }

fn why(t: Trouble) -> io::Error { let kind = if matches!(t, Trouble::Slow) { io::ErrorKind::TimedOut } else { io::ErrorKind::Other }; io::Error::new(kind, t.why()) }

#[async_trait]
impl TransportFactory for Pipe {
    async fn create_transport(&self) -> Result<(Arc<dyn Transport>, async_channel::Receiver<TransportEvent>), TransportError> {
        let from = [("origin".to_string(), WHATSAPP_WEB_ORIGIN.to_string())];
        let mut got = Err(Trouble::Slow);
        // The usual port, and the one there is for networks that close that.
        for url in WHATSAPP_WEB_WS_URLS {
            let url = match made_up() { Some(at) => format!("http://{at}/ws/chat"), None => url.replace("wss://", "https://") };
            got = self.0.socket(&url, &from, WAIT).await;
            if got.is_ok() { break }
        }
        let (out, mut come) = got.map_err(why)?.split();
        let (tell, told) = async_channel::bounded(64);
        let over = Arc::new(Notify::new());
        let _ = tell.send(TransportEvent::Connected).await;
        let ended = over.clone();
        tokio::spawn(async move {
            let reason = loop {
                let m = tokio::select! { m = come.next() => m, () = ended.notified() => break DisconnectReason::Unknown };
                match m {
                    Some(Ok(Message::Binary(b))) => if tell.send(TransportEvent::DataReceived(b)).await.is_err() { return },
                    Some(Ok(Message::Close(c))) => break DisconnectReason::ServerClose { code: c.as_ref().map(|c| c.code.into()), reason: c.map(|c| c.reason.to_string()).unwrap_or_default() },
                    Some(Ok(_)) => {}
                    Some(Err(e)) => break DisconnectReason::ReadError(e.to_string()),
                    None => break DisconnectReason::StreamEnded,
                }
            };
            let _ = tell.send(TransportEvent::Disconnected(reason)).await;
        });
        Ok((Arc::new(Open { out: Mutex::new(Some(out)), over }), told))
    }
}

#[async_trait]
impl Transport for Open {
    async fn send(&self, data: Bytes) -> Result<(), TransportError> {
        match self.out.lock().await.as_mut() { Some(out) => Ok(out.send(Message::Binary(data)).await?), None => Err("the connection is closed".into()) }
    }
    async fn disconnect(&self) {
        let out = self.out.lock().await.take();
        if let Some(mut out) = out { let _ = timeout(Duration::from_secs(2), out.close()).await; }
        self.over.notify_one();
    }
}

/// Where to, and with what said beside it.
fn place(url: String, headers: HashMap<String, String>) -> (String, Vec<(String, String)>) {
    let url = match (made_up(), url.strip_prefix("https://")) { (Some(at), Some(rest)) => format!("http://{at}/{rest}"), _ => url };
    (url, headers.into_iter().filter(|(k, _)| !k.eq_ignore_ascii_case("content-length") && !k.eq_ignore_ascii_case("content-type")).collect())
}

#[async_trait]
impl HttpClient for Pipe {
    async fn execute(&self, r: HttpRequest) -> Result<HttpResponse, HttpError> {
        let how = if r.method == "POST" { Method::POST } else { Method::GET };
        let (url, headers) = place(r.url, r.headers);
        let body = r.body.map(|b| Body::Raw("application/octet-stream", b.into()));
        let got = self.0.ask(how, &url, &headers, body, FILE, Duration::from_secs(60)).await.map_err(|t| HttpError::from(why(t)))?;
        Ok(HttpResponse::new(got.status, got.body))
    }

    // A file somebody sent comes piece by piece, and is stopped at once when it turns out bigger than it may be.
    fn supports_async_streaming(&self) -> bool { true }
    fn execute_async_streaming(&self, r: HttpRequest) -> Option<BoxFuture<'_, Result<AsyncStreamingHttpResponse, HttpError>>> {
        Some(Box::pin(async move {
            let (url, headers) = place(r.url, r.headers);
            let got = self.0.start(&url, &headers, WAIT).await.map_err(|t| HttpError::from(why(t)))?;
            let status = got.status().as_u16();
            let pieces = try_unfold(got, |mut got| async move { Ok(piece(&mut got, WAIT).await.map_err(why)?.map(|p| (p, got))) });
            Ok(AsyncStreamingHttpResponse::new(status, Box::pin(Box::pin(pieces).into_async_read())))
        }))
    }
}
