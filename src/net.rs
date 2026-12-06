use std::{
    env,
    net::{IpAddr, SocketAddr},
    time::{Duration, SystemTime},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Incoming},
    client::conn::http1,
    header::{self, HeaderMap, HeaderName, HeaderValue},
};
use hyper_util::rt::TokioIo;
use ipnet::IpNet;
use percent_encoding::percent_decode_str;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, lookup_host},
    task::JoinHandle,
    time::timeout,
};
use tokio_native_tls::TlsConnector;
use url::{Host, Position, Url};

use crate::{CancellationToken, Error, MediaCandidate, Result};

const YOUTUBE_RANGE_BYTES: u64 = 11_862_014;

#[derive(Clone, Default)]
pub enum Proxy {
    /// Ignore environment routing and use the locally validated public destination.
    #[default]
    Direct,
    /// Snapshot HTTPS_PROXY, ALL_PROXY and NO_PROXY (with lowercase equivalents).
    /// With only HTTP_PROXY set, HTTPS requests fail until a HTTPS route is configured.
    Environment,
    /// Require this HTTP(S) CONNECT proxy. URL user information enables Basic proxy auth.
    Explicit(String),
}

#[derive(Clone)]
pub struct NetworkOptions {
    pub proxy: Proxy,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub operation_timeout: Duration,
    pub max_json_bytes: usize,
    pub max_media_bytes: u64,
    pub max_redirects: u8,
}

impl Default for NetworkOptions {
    fn default() -> Self {
        Self {
            proxy: Proxy::Direct,
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(15),
            operation_timeout: Duration::from_secs(30),
            max_json_bytes: 256 * 1024,
            max_media_bytes: 256 * 1024 * 1024,
            max_redirects: 3,
        }
    }
}

pub(crate) struct Transport {
    options: NetworkOptions,
    route: Route,
    tls: TlsConnector,
    #[cfg(test)]
    test_origins: Vec<&'static str>,
}

#[derive(Clone, Copy, Default)]
pub(crate) enum Redirects {
    #[default]
    SameOrigin,
    YoutubeCdn,
}

#[derive(Default)]
struct RequestOptions {
    headers: HeaderMap,
    body: Option<Bytes>,
    redirects: Redirects,
    range: Option<MediaRange>,
}

#[derive(Clone, Copy)]
struct MediaRange {
    start: u64,
    end: u64,
    total: u64,
}

impl MediaRange {
    fn length(self) -> u64 {
        self.end - self.start + 1
    }
}

enum Route {
    Direct,
    Proxy {
        endpoint: Endpoint,
        exclusions: Vec<Exclusion>,
    },
    Missing,
}

struct Endpoint {
    host: String,
    port: u16,
    tls: bool,
    authorization: Option<HeaderValue>,
}

enum Exclusion {
    All,
    Host(String),
    Network(IpNet),
}

impl Route {
    fn new(proxy: &Proxy, read: impl Fn(&str) -> Result<Option<String>>) -> Result<Self> {
        let get = |upper, lower| {
            let upper = read(upper)?.filter(|s| !s.trim().is_empty());
            match upper {
                Some(value) => Ok::<_, Error>(Some(value)),
                None => Ok(read(lower)?.filter(|s| !s.trim().is_empty())),
            }
        };
        let (endpoint, exclusions) = match proxy {
            Proxy::Direct => return Ok(Self::Direct),
            Proxy::Explicit(value) => (Endpoint::parse(value)?, Vec::new()),
            Proxy::Environment => {
                let proxy = match get("HTTPS_PROXY", "https_proxy")? {
                    Some(value) => Some(value),
                    None => get("ALL_PROXY", "all_proxy")?,
                };
                let Some(proxy) = proxy else {
                    return if get("HTTP_PROXY", "http_proxy")?.is_some() {
                        Ok(Self::Missing)
                    } else {
                        Ok(Self::Direct)
                    };
                };
                let exclusions = get("NO_PROXY", "no_proxy")?.unwrap_or_default();
                let exclusions = exclusions
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Exclusion::parse)
                    .collect::<Result<_>>()?;
                (Endpoint::parse(&proxy)?, exclusions)
            }
        };
        Ok(Self::Proxy {
            endpoint,
            exclusions,
        })
    }
}

impl Endpoint {
    fn parse(value: &str) -> Result<Self> {
        let invalid = || Error::Configuration("expected an HTTP(S) proxy origin");
        if value.len() > 4096 {
            return Err(invalid());
        }
        let url = Url::parse(value).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        let host = hostname(&url).ok_or_else(invalid)?.to_owned();
        let port = url
            .port_or_known_default()
            .filter(|port| *port != 0)
            .ok_or_else(invalid)?;
        let authorization = if !url.username().is_empty() || url.password().is_some() {
            let username = percent_decode_str(url.username())
                .decode_utf8()
                .map_err(|_| invalid())?;
            let password = percent_decode_str(url.password().unwrap_or(""))
                .decode_utf8()
                .map_err(|_| invalid())?;
            if username.contains(':')
                || username
                    .chars()
                    .chain(password.chars())
                    .any(char::is_control)
            {
                return Err(invalid());
            }
            let mut value = HeaderValue::from_str(&format!(
                "Basic {}",
                STANDARD.encode(format!("{username}:{password}"))
            ))
            .map_err(|_| invalid())?;
            value.set_sensitive(true);
            Some(value)
        } else {
            None
        };
        Ok(Self {
            host,
            port,
            tls: url.scheme() == "https",
            authorization,
        })
    }
}

impl Exclusion {
    fn parse(value: &str) -> Result<Self> {
        if value == "*" {
            return Ok(Self::All);
        }
        if let Ok(net) = value.parse() {
            return Ok(Self::Network(net));
        }
        let value = value.strip_suffix(":443").unwrap_or(value);
        if let Ok(ip) = value
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
        {
            return Ok(Self::Network(IpNet::from(ip)));
        }
        let host = value
            .trim_start_matches('.')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(Error::Configuration("unsupported NO_PROXY rule"));
        }
        Ok(Self::Host(host))
    }

    fn matches(&self, host: &str, addresses: &[SocketAddr]) -> bool {
        match self {
            Self::All => true,
            Self::Host(rule) => {
                let host = host.trim_end_matches('.');
                host == rule
                    || host
                        .strip_suffix(rule)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            }
            Self::Network(rule) => addresses.iter().any(|addr| rule.contains(&addr.ip())),
        }
    }
}

impl Transport {
    #[cfg(test)]
    pub(crate) fn trust_test_root(&mut self, der: &[u8]) {
        self.tls = native_tls::TlsConnector::builder()
            .add_root_certificate(native_tls::Certificate::from_der(der).unwrap())
            .build()
            .unwrap()
            .into();
    }

    #[cfg(test)]
    pub(crate) fn pin_test_origins(&mut self, origins: Vec<&'static str>) {
        self.test_origins = origins;
    }

    pub(crate) fn new(options: NetworkOptions) -> Result<Self> {
        if options.connect_timeout.is_zero()
            || options.read_timeout.is_zero()
            || options.operation_timeout.is_zero()
            || !(1..=8 * 1024 * 1024).contains(&options.max_json_bytes)
            || options.max_media_bytes == 0
            || options.max_redirects > 10
        {
            return Err(Error::Configuration(
                "invalid HTTP timeouts, size or redirect limits",
            ));
        }
        let route = Route::new(&options.proxy, |name| match env::var(name) {
            Ok(value) => Ok(Some(value)),
            Err(env::VarError::NotPresent) => Ok(None),
            Err(env::VarError::NotUnicode(_)) => {
                Err(Error::Configuration("proxy environment value is not UTF-8"))
            }
        })?;
        let tls = native_tls::TlsConnector::new()
            .map_err(|_| Error::Configuration("failed to initialize system TLS"))?
            .into();
        Ok(Self {
            options,
            route,
            tls,
            #[cfg(test)]
            test_origins: Vec::new(),
        })
    }

    pub(crate) async fn json(
        &self,
        url: &Url,
        credential: Option<(HeaderName, HeaderValue)>,
        cancel: &CancellationToken,
    ) -> Result<serde_json::Value> {
        let mut options = RequestOptions::default();
        if let Some((name, value)) = credential {
            options.headers.insert(name, value);
        }
        self.json_request(url, &options, cancel).await
    }

    pub(crate) async fn post_json(
        &self,
        url: &Url,
        mut headers: HeaderMap,
        value: &serde_json::Value,
        cancel: &CancellationToken,
    ) -> Result<serde_json::Value> {
        let body = serde_json::to_vec(value).map_err(|_| Error::InvalidResponse)?;
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let options = RequestOptions {
            headers,
            body: Some(body.into()),
            redirects: Redirects::SameOrigin,
            range: None,
        };
        self.json_request(url, &options, cancel).await
    }

    async fn json_request(
        &self,
        url: &Url,
        options: &RequestOptions,
        cancel: &CancellationToken,
    ) -> Result<serde_json::Value> {
        bounded(cancel, self.options.operation_timeout, async {
            let mut body = self
                .follow(url, options, "application/json", cancel)
                .await?;
            body.cap = self.options.max_json_bytes as u64;
            body.check_size()?;
            let media_type = body
                .response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .map(str::trim);
            if !media_type.is_some_and(|value| value.eq_ignore_ascii_case("application/json")) {
                return Err(Error::InvalidResponse);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = body.next(cancel).await? {
                bytes.extend_from_slice(&chunk);
            }
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)
        })
        .await
    }

    pub(crate) async fn open_media(
        &self,
        candidate: &MediaCandidate,
        cancel: &CancellationToken,
    ) -> Result<MediaDownload> {
        if candidate
            .content_length
            .is_some_and(|size| size > self.options.max_media_bytes)
        {
            return Err(Error::LimitExceeded);
        }
        let mut ranges = candidate
            .content_length
            .filter(|_| {
                matches!(candidate.redirects, Redirects::YoutubeCdn)
                    && !candidate
                        .url
                        .query_pairs()
                        .any(|(key, _)| key == "rn" || key == "range")
            })
            .map(|length| YoutubeRanges {
                url: candidate.url.clone(),
                length,
                position: 0,
                expires_at: candidate.expires_at,
            });
        let download = match &mut ranges {
            Some(ranges) => ranges
                .open_next(self, cancel)
                .await?
                .ok_or(Error::InvalidResponse)?,
            None => {
                self.media(&candidate.url, candidate.redirects, None, cancel)
                    .await?
            }
        };
        Ok(MediaDownload {
            download,
            ranges,
            finished: false,
        })
    }

    async fn media(
        &self,
        url: &Url,
        redirects: Redirects,
        range: Option<MediaRange>,
        cancel: &CancellationToken,
    ) -> Result<Download> {
        bounded(cancel, self.options.operation_timeout, async {
            let options = RequestOptions {
                redirects,
                range,
                ..RequestOptions::default()
            };
            let mut body = self
                .follow(url, &options, "audio/*, application/octet-stream", cancel)
                .await?;
            body.cap = self.options.max_media_bytes;
            body.check_size()?;
            let headers = body.response.headers();
            let chunked = headers
                .get(header::TRANSFER_ENCODING)
                .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"chunked"));
            if body.expected == Some(0) || (body.expected.is_none() && !chunked) {
                return Err(Error::InvalidResponse);
            }
            if let Some(range) = range {
                let length = range.length();
                if let Some(reported) = body.expected {
                    if reported < length {
                        return Err(Error::Truncated);
                    }
                    if reported > length {
                        return Err(Error::InvalidResponse);
                    }
                }
                body.expected = Some(length);
                body.cap = length;
            }
            Ok(body)
        })
        .await
    }

    async fn follow(
        &self,
        url: &Url,
        options: &RequestOptions,
        accept: &'static str,
        cancel: &CancellationToken,
    ) -> Result<Download> {
        validate_origin(url)?;
        if matches!(options.redirects, Redirects::YoutubeCdn) && !youtube_media_url(url) {
            return Err(Error::DestinationDenied);
        }
        let mut location = url.clone();
        for step in 0..=self.options.max_redirects {
            let mut download = self.request(&location, options, accept, cancel).await?;
            let status = download.response.status();
            match status {
                StatusCode::OK | StatusCode::PARTIAL_CONTENT => {
                    let content_range = download.response.headers().get(header::CONTENT_RANGE);
                    let valid_range = match (status, options.range, content_range) {
                        (StatusCode::OK, _, None) => true,
                        (StatusCode::PARTIAL_CONTENT, Some(range), Some(value)) => {
                            let expected =
                                format!("bytes {}-{}/{}", range.start, range.end, range.total);
                            value.as_bytes().eq_ignore_ascii_case(expected.as_bytes())
                        }
                        _ => false,
                    };
                    if !valid_range
                        || download
                            .response
                            .headers()
                            .get_all(header::CONTENT_ENCODING)
                            .iter()
                            .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
                    {
                        return Err(Error::InvalidResponse);
                    }
                    download.expected = download.response.body().size_hint().exact();
                    return Ok(download);
                }
                StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
                    if step < self.options.max_redirects =>
                {
                    if options.body.is_some()
                        && !matches!(
                            status,
                            StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT
                        )
                    {
                        return Err(Error::InvalidResponse);
                    }
                    let target = download
                        .response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|header| header.to_str().ok())
                        .ok_or(Error::InvalidResponse)?;
                    location = location
                        .join(target)
                        .map_err(|_| Error::DestinationDenied)?;
                    validate_origin(&location)?;
                    let allowed = match options.redirects {
                        Redirects::SameOrigin => location.origin() == url.origin(),
                        Redirects::YoutubeCdn => youtube_media_url(&location),
                    };
                    if !allowed {
                        return Err(Error::DestinationDenied);
                    }
                }
                StatusCode::FORBIDDEN | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS
                    if matches!(options.redirects, Redirects::YoutubeCdn) =>
                {
                    return Err(Error::MediaAccessDenied {
                        status: status.as_u16(),
                    });
                }
                _ => return Err(status_error(status)),
            }
        }
        Err(Error::InvalidResponse)
    }

    async fn request(
        &self,
        url: &Url,
        options: &RequestOptions,
        accept: &'static str,
        cancel: &CancellationToken,
    ) -> Result<Download> {
        let io = bounded(
            cancel,
            self.options.connect_timeout,
            self.connect(url, cancel),
        )
        .await?;
        let method = if options.body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let mut request = Request::builder()
            .method(method)
            .uri(&url[Position::BeforePath..Position::AfterQuery])
            .header(
                header::HOST,
                &url[Position::BeforeHost..Position::AfterPort],
            )
            .header(header::CONNECTION, "close")
            .header(header::ACCEPT, accept)
            .header(
                header::USER_AGENT,
                concat!("ferrite-yt-source/", env!("CARGO_PKG_VERSION")),
            )
            .body(Full::new(options.body.clone().unwrap_or_default()))
            .map_err(|_| Error::InvalidResponse)?;
        request.headers_mut().extend(options.headers.clone());
        let (response, driver) = bounded(
            cancel,
            self.options.read_timeout,
            send(io, request, false, cancel),
        )
        .await?;
        Ok(Download {
            response,
            _driver: driver,
            idle: self.options.read_timeout,
            cap: 0,
            expected: None,
            received: 0,
            terminal: false,
        })
    }

    async fn connect(&self, url: &Url, cancel: &CancellationToken) -> Result<Io> {
        let host = hostname(url).ok_or(Error::DestinationDenied)?;
        if matches!(self.route, Route::Missing) {
            return Err(Error::ProxyRoute);
        }
        let addresses = self.resolve_origin(host).await?;
        if addresses.is_empty() {
            return Err(Error::DestinationDenied);
        }
        let (io, proxy): (Io, bool) = match &self.route {
            Route::Proxy {
                endpoint,
                exclusions,
            } => {
                if exclusions.iter().any(|rule| rule.matches(host, &addresses)) {
                    return Err(Error::ProxyRoute);
                }
                let address = addresses
                    .iter()
                    .find(|address| address.is_ipv4())
                    .unwrap_or(&addresses[0]);
                (self.tunnel(endpoint, *address, cancel).await?, true)
            }
            Route::Direct => (
                Box::new(
                    TcpStream::connect(addresses.as_slice())
                        .await
                        .map_err(|_| Error::Network)?,
                ),
                false,
            ),
            Route::Missing => return Err(Error::ProxyRoute),
        };
        let stream = self.tls.connect(host, io).await.map_err(|_| {
            if proxy {
                Error::ProxyFailure
            } else {
                Error::Network
            }
        })?;
        Ok(Box::new(stream))
    }

    async fn resolve_origin(&self, host: &str) -> Result<Vec<SocketAddr>> {
        #[cfg(test)]
        if self.test_origins.contains(&host) {
            return Ok(vec![SocketAddr::from(([1, 1, 1, 1], 443))]);
        }
        Ok(lookup_host((host, 443))
            .await
            .map_err(|_| Error::Network)?
            .take(32)
            .filter(|address| is_public(address.ip()))
            .collect())
    }

    async fn tunnel(
        &self,
        endpoint: &Endpoint,
        address: SocketAddr,
        cancel: &CancellationToken,
    ) -> Result<Io> {
        let tcp = TcpStream::connect((endpoint.host.as_str(), endpoint.port))
            .await
            .map_err(|_| Error::ProxyFailure)?;
        let io: Io = if endpoint.tls {
            Box::new(
                self.tls
                    .connect(&endpoint.host, tcp)
                    .await
                    .map_err(|_| Error::ProxyFailure)?,
            )
        } else {
            Box::new(tcp)
        };
        // Send the validated address itself. The proxy has no origin hostname to look up again.
        let authority = address.to_string();
        let mut request = Request::builder()
            .method(Method::CONNECT)
            .uri(&authority)
            .header(header::HOST, &authority)
            .body(Full::new(Bytes::new()))
            .map_err(|_| Error::ProxyFailure)?;
        if let Some(credentials) = &endpoint.authorization {
            request
                .headers_mut()
                .insert(header::PROXY_AUTHORIZATION, credentials.clone());
        }
        let (response, _driver) = send(io, request, true, cancel)
            .await
            .map_err(|_| Error::ProxyFailure)?;
        if !response.status().is_success() {
            return Err(Error::ProxyFailure);
        }
        let upgraded = hyper::upgrade::on(response)
            .await
            .map_err(|_| Error::ProxyFailure)?;
        Ok(Box::new(TokioIo::new(upgraded)))
    }
}

pub(crate) fn parse_origin(raw: &str) -> Result<Url> {
    if raw.len() > 4096
        || raw.contains('\\')
        || !raw.split_once("://").is_some_and(|(_, authority)| {
            !authority
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .contains('@')
        })
    {
        return Err(Error::DestinationDenied);
    }
    let url = Url::parse(raw).map_err(|_| Error::DestinationDenied)?;
    validate_origin(&url)?;
    Ok(url)
}

pub(crate) fn youtube_media_url(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| host == "googlevideo.com" || host.ends_with(".googlevideo.com"))
        && url.path() == "/videoplayback"
}

fn validate_origin(url: &Url) -> Result<()> {
    let allowed = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= 4096
        && match url.host() {
            Some(Host::Domain(host)) => {
                host.contains('.') && !host.trim_end_matches('.').ends_with(".localhost")
            }
            Some(Host::Ipv4(ip)) => is_public(ip.into()),
            Some(Host::Ipv6(ip)) => is_public(ip.into()),
            None => false,
        };
    if allowed {
        Ok(())
    } else {
        Err(Error::DestinationDenied)
    }
}

fn hostname(url: &Url) -> Option<&str> {
    url.host_str()
        .map(|host| host.trim_start_matches('[').trim_end_matches(']'))
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            matches!(ip.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x01ff | 0x0db8, ..] | [0x2002 | 0x3fff, ..]
                )
        }
    }
}

fn status_error(status: StatusCode) -> Error {
    match status {
        StatusCode::UNAUTHORIZED => Error::AuthenticationRequired,
        StatusCode::FORBIDDEN | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS => Error::AccessDenied,
        StatusCode::NOT_FOUND | StatusCode::GONE => Error::NotFound,
        StatusCode::TOO_MANY_REQUESTS => Error::RateLimited,
        status if status.is_server_error() => Error::Temporary,
        _ => Error::InvalidResponse,
    }
}

pub(crate) async fn bounded<T>(
    cancel: &CancellationToken,
    duration: Duration,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(Error::Cancelled),
        result = timeout(duration, future) => result.map_err(|_| Error::Timeout)?,
    }
}

trait AsyncIo: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> AsyncIo for T {}
type Io = Box<dyn AsyncIo>;

async fn send(
    io: Io,
    request: Request<Full<Bytes>>,
    upgrade: bool,
    cancel: &CancellationToken,
) -> Result<(Response<Incoming>, Driver)> {
    let (mut sender, connection) = http1::Builder::new()
        .read_buf_exact_size(Some(16 * 1024))
        .max_headers(64)
        .handshake(TokioIo::new(io))
        .await
        .map_err(|_| Error::Network)?;
    let cancel = cancel.clone();
    let driver = Driver(tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {}
            _ = async {
                if upgrade {
                    let _ = connection.with_upgrades().await;
                } else {
                    let _ = connection.await;
                }
            } => {}
        }
    }));
    let response = sender
        .send_request(request)
        .await
        .map_err(|_| Error::Network)?;
    Ok((response, driver))
}

struct Driver(JoinHandle<()>);

impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) struct Download {
    response: Response<Incoming>,
    _driver: Driver,
    idle: Duration,
    cap: u64,
    expected: Option<u64>,
    received: u64,
    terminal: bool,
}

pub(crate) struct MediaDownload {
    download: Download,
    ranges: Option<YoutubeRanges>,
    finished: bool,
}

impl MediaDownload {
    pub(crate) async fn next(
        &mut self,
        transport: &Transport,
        cancel: &CancellationToken,
    ) -> Result<Option<Bytes>> {
        if self.finished {
            return Ok(None);
        }
        let result = self.read_next(transport, cancel).await;
        if !matches!(result, Ok(Some(_))) {
            self.finished = true;
        }
        result
    }

    async fn read_next(
        &mut self,
        transport: &Transport,
        cancel: &CancellationToken,
    ) -> Result<Option<Bytes>> {
        if let Some(bytes) = self.download.next(cancel).await? {
            return Ok(Some(bytes));
        }
        let Some(ranges) = &mut self.ranges else {
            return Ok(None);
        };
        let Some(next) = ranges.open_next(transport, cancel).await? else {
            return Ok(None);
        };
        self.download = next;
        self.download.next(cancel).await
    }
}

struct YoutubeRanges {
    url: Url,
    length: u64,
    position: u64,
    expires_at: Option<SystemTime>,
}

impl YoutubeRanges {
    async fn open_next(
        &mut self,
        transport: &Transport,
        cancel: &CancellationToken,
    ) -> Result<Option<Download>> {
        if self.position == self.length {
            return Ok(None);
        }
        if self
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(Error::Expired);
        }
        let end = self
            .position
            .saturating_add(YOUTUBE_RANGE_BYTES)
            .min(self.length);
        let range = MediaRange {
            start: self.position,
            end: end - 1,
            total: self.length,
        };
        let mut url = self.url.clone();
        url.query_pairs_mut()
            .append_pair("range", &format!("{}-{}", range.start, range.end));
        let download = transport
            .media(&url, Redirects::YoutubeCdn, Some(range), cancel)
            .await?;
        self.position = end;
        Ok(Some(download))
    }
}

impl Download {
    fn check_size(&self) -> Result<()> {
        if self.expected.is_some_and(|size| size > self.cap) {
            return Err(Error::LimitExceeded);
        }
        Ok(())
    }

    pub(crate) async fn next(&mut self, cancel: &CancellationToken) -> Result<Option<Bytes>> {
        if self.terminal {
            return Ok(None);
        }
        let result = bounded(cancel, self.idle, async {
            while let Some(frame) = self.response.frame().await {
                let frame = frame.map_err(|error| {
                    if error.is_incomplete_message()
                        || self.expected.is_some_and(|n| self.received < n)
                    {
                        Error::Truncated
                    } else {
                        Error::Network
                    }
                })?;
                if let Ok(data) = frame.into_data() {
                    self.received = self
                        .received
                        .checked_add(data.len() as u64)
                        .ok_or(Error::LimitExceeded)?;
                    if self.received > self.cap {
                        return Err(Error::LimitExceeded);
                    }
                    return Ok(Some(data));
                }
            }
            if self.expected.is_some_and(|n| self.received != n) {
                return Err(Error::Truncated);
            }
            Ok(None)
        })
        .await;
        if !matches!(result, Ok(Some(_))) {
            self.terminal = true;
            self._driver.0.abort();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_route_is_explicitly_selected_or_denied() {
        let read = |key: &str| {
            Ok(match key {
                "HTTPS_PROXY" => Some("http://https-proxy.example:8888".to_owned()),
                "https_proxy" => Some("http://other.example:8888".to_owned()),
                "ALL_PROXY" => Some("http://all-proxy.example:8888".to_owned()),
                "NO_PROXY" => Some(".youtube.com,1.1.1.0/24".to_owned()),
                _ => None,
            })
        };
        let Route::Proxy {
            endpoint,
            exclusions,
        } = Route::new(&Proxy::Environment, read).unwrap()
        else {
            panic!("missing environment proxy");
        };
        assert_eq!(endpoint.host, "https-proxy.example");
        assert!(exclusions[0].matches("www.youtube.com", &[]));
        assert!(!exclusions[0].matches("fakeyoutube.com", &[]));
        assert!(exclusions[1].matches("example.org", &["1.1.1.1:443".parse().unwrap()]));
        let Route::Proxy {
            endpoint,
            exclusions,
        } = Route::new(
            &Proxy::Explicit("http://override.example:8888".to_owned()),
            read,
        )
        .unwrap()
        else {
            panic!("missing explicit proxy");
        };
        assert_eq!(endpoint.host, "override.example");
        assert!(exclusions.is_empty());
        assert!(matches!(
            Route::new(&Proxy::Direct, read),
            Ok(Route::Direct)
        ));
        assert!(matches!(
            Route::new(&Proxy::Environment, |key| Ok(
                (key == "HTTP_PROXY").then(|| "http://http-only.example:8888".to_owned())
            )),
            Ok(Route::Missing)
        ));
    }
}
