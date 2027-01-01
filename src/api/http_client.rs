use std::collections::HashMap;
use std::mem;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll};
use std::time::Duration;

use anyhow::anyhow;
use bytes::Bytes;
use futures::{AsyncRead, FutureExt as _, Stream, TryStreamExt as _};
use gpui::http_client::{self, AsyncBody, Inner, RedirectPolicy, RequestTimeout, Url, http};
use reqwest::{header::HeaderValue, redirect};

const DEFAULT_CAPACITY: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum RedirectPolicyKey {
    NoFollow,
    FollowLimit(u32),
    FollowAll,
}

/// 基于标准 `reqwest 0.12` 的 GPUI `HttpClient` 适配器，直连且不自动读取系统代理。
///
/// 复用应用持有的 Tokio 运行时，并按请求级 `RedirectPolicy` 缓存连接池相同的客户端实例。
pub struct DirectHttpClient {
    client: reqwest::Client,
    handle: tokio::runtime::Handle,
    by_policy: Mutex<HashMap<RedirectPolicyKey, reqwest::Client>>,
}

impl DirectHttpClient {
    pub fn new(handle: tokio::runtime::Handle) -> reqwest::Result<Self> {
        let client = Self::build_client(redirect::Policy::default())?;
        Ok(Self {
            client,
            handle,
            by_policy: Mutex::new(HashMap::new()),
        })
    }

    fn build_client(policy: redirect::Policy) -> reqwest::Result<reqwest::Client> {
        reqwest::Client::builder()
            .no_proxy()
            .use_rustls_tls()
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(30))
            .http2_keep_alive_interval(Duration::from_secs(15))
            .http2_keep_alive_timeout(Duration::from_secs(10))
            .http2_keep_alive_while_idle(true)
            .redirect(policy)
            .build()
    }

    fn client_for(&self, policy: Option<&RedirectPolicy>) -> reqwest::Result<reqwest::Client> {
        let Some(policy) = policy else {
            return Ok(self.client.clone());
        };
        let (key, redirect_policy) = match policy {
            RedirectPolicy::NoFollow => (RedirectPolicyKey::NoFollow, redirect::Policy::none()),
            RedirectPolicy::FollowLimit(limit) => (
                RedirectPolicyKey::FollowLimit(*limit),
                redirect::Policy::limited(*limit as usize),
            ),
            RedirectPolicy::FollowAll => {
                (RedirectPolicyKey::FollowAll, redirect::Policy::limited(100))
            }
        };
        let mut clients = self
            .by_policy
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(client) = clients.get(&key) {
            return Ok(client.clone());
        }
        let client = Self::build_client(redirect_policy)?;
        clients.insert(key, client.clone());
        Ok(client)
    }
}

struct StreamReader {
    reader: Option<Pin<Box<dyn AsyncRead + Send + Sync>>>,
    buf: Vec<u8>,
}

impl StreamReader {
    fn new(reader: Pin<Box<dyn AsyncRead + Send + Sync>>) -> Self {
        Self {
            reader: Some(reader),
            buf: vec![0; DEFAULT_CAPACITY],
        }
    }
}

impl Stream for StreamReader {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        let Some(reader) = this.reader.as_mut() else {
            return Poll::Ready(None);
        };
        match reader.as_mut().poll_read(cx, &mut this.buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => {
                this.reader = None;
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(Ok(0)) => {
                this.reader = None;
                Poll::Ready(None)
            }
            Poll::Ready(Ok(read)) => {
                Poll::Ready(Some(Ok(Bytes::copy_from_slice(&this.buf[..read]))))
            }
        }
    }
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl http_client::HttpClient for DirectHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        req: http::Request<AsyncBody>,
    ) -> futures::future::BoxFuture<'static, anyhow::Result<http_client::Response<AsyncBody>>> {
        let (parts, body) = req.into_parts();
        let client = match self.client_for(parts.extensions.get::<RedirectPolicy>()) {
            Ok(client) => client,
            Err(error) => return futures::future::ready(Err(error.into())).boxed(),
        };
        let mut request_builder = client.request(parts.method, parts.uri.to_string());
        request_builder = request_builder.headers(parts.headers);
        if let Some(timeout) = parts.extensions.get::<RequestTimeout>() {
            request_builder = request_builder.timeout(timeout.0);
        }
        let request = request_builder.body(match body.0 {
            Inner::Empty => reqwest::Body::default(),
            Inner::Bytes(cursor) => cursor.into_inner().into(),
            Inner::AsyncReader(reader) => reqwest::Body::wrap_stream(StreamReader::new(reader)),
        });

        let handle = self.handle.clone();
        async move {
            let join_handle = handle.spawn(async { request.send().await });
            let _abort = AbortOnDrop(join_handle.abort_handle());
            let mut response = join_handle.await?.map_err(reqwest::Error::without_url)?;

            let headers = mem::take(response.headers_mut());
            let mut builder = http::Response::builder()
                .status(response.status().as_u16())
                .version(response.version());
            *builder.headers_mut().unwrap() = headers;

            let bytes = response
                .bytes_stream()
                .map_err(futures::io::Error::other)
                .into_async_read();
            builder
                .body(AsyncBody::from_reader(bytes))
                .map_err(|error| anyhow!(error))
        }
        .boxed()
    }
}
