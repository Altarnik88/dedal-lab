use crate::{AdapterCall, BoxFut};
use adapter_protocol::{normalize_authority, sign, SignInput, SignedHeaders, SigningKey};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;

pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Operation {
    pub method: String,
    pub path_and_query: String,
    pub body: Vec<u8>,
    pub actor: String,
    pub capability: String,
    pub idempotency_key: Option<String>,
    pub extra_headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("adapter url must be absolute https without userinfo")]
    Url,
    #[error("resolved address is not a public unicast destination")]
    Blocked,
    #[error("dns answer changed before connect")]
    Rebinding,
    #[error("adapter redirected; redirects are not followed")]
    Redirect,
    #[error("adapter response exceeded the size limit")]
    TooLarge,
    #[error("adapter timed out")]
    Timeout,
    #[error("adapter transport failed")]
    Transport,
    #[error("tls certificate or hostname verification failed")]
    Tls,
}

pub const fn fixture_dial_linked() -> bool {
    cfg!(all(feature = "test-resolver", debug_assertions))
}

pub trait Resolve: Send + Sync {
    fn lookup<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> BoxFut<'a, Result<Vec<SocketAddr>, ClientError>>;
}

pub trait Dial: Send + Sync {
    fn connect<'a>(&'a self, addr: SocketAddr) -> BoxFut<'a, Result<TcpStream, ClientError>>;
}

pub struct TcpDial;

impl Dial for TcpDial {
    fn connect<'a>(&'a self, addr: SocketAddr) -> BoxFut<'a, Result<TcpStream, ClientError>> {
        Box::pin(async move {
            TcpStream::connect(addr)
                .await
                .map_err(|_| ClientError::Transport)
        })
    }
}

#[allow(dead_code)]
pub struct SystemResolver;

impl Resolve for SystemResolver {
    fn lookup<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> BoxFut<'a, Result<Vec<SocketAddr>, ClientError>> {
        let host = host.to_owned();
        Box::pin(async move {
            if let Ok(ip) = host.parse::<IpAddr>() {
                return Ok(vec![SocketAddr::new(ip, port)]);
            }
            let joined = format!("{host}:{port}");
            tokio::task::spawn_blocking(move || {
                joined
                    .to_socket_addrs()
                    .map(|iter| iter.collect::<Vec<_>>())
                    .map_err(|_| ClientError::Transport)
            })
            .await
            .map_err(|_| ClientError::Transport)?
        })
    }
}

pub struct SeqResolver {
    answers: Mutex<Vec<Vec<SocketAddr>>>,
}

impl SeqResolver {
    pub fn new(answers: Vec<Vec<SocketAddr>>) -> Self {
        Self {
            answers: Mutex::new(answers),
        }
    }
}

impl Resolve for SeqResolver {
    fn lookup<'a>(
        &'a self,
        _host: &'a str,
        _port: u16,
    ) -> BoxFut<'a, Result<Vec<SocketAddr>, ClientError>> {
        Box::pin(async move {
            let mut answers = self.answers.lock().await;
            if answers.is_empty() {
                Err(ClientError::Transport)
            } else {
                Ok(answers.remove(0))
            }
        })
    }
}

pub struct ProductionClient<R, D = TcpDial> {
    base: url::Url,
    resolver: R,
    dial: D,
    tls: Arc<ClientConfig>,
    key: SigningKey,
    dials: AtomicUsize,
}

impl<R: Resolve + 'static> ProductionClient<R, TcpDial> {
    pub fn new(base: &str, resolver: R, key: SigningKey) -> Result<Self, ClientError> {
        Self::with_transport(base, resolver, TcpDial, key, default_roots())
    }
}

impl<R: Resolve + 'static, D: Dial + 'static> ProductionClient<R, D> {
    pub fn with_transport(
        base: &str,
        resolver: R,
        dial: D,
        key: SigningKey,
        roots: rustls::RootCertStore,
    ) -> Result<Self, ClientError> {
        let url = url::Url::parse(base).map_err(|_| ClientError::Url)?;
        if url.username() != "" || url.password().is_some() {
            return Err(ClientError::Url);
        }
        if url.scheme() != "https" || url.host_str().is_none() {
            return Err(ClientError::Url);
        }
        let tls = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Self {
            base: url,
            resolver,
            dial,
            tls: Arc::new(tls),
            key,
            dials: AtomicUsize::new(0),
        })
    }

    pub fn dials(&self) -> usize {
        self.dials.load(Ordering::SeqCst)
    }

    pub async fn execute(&self, operation: Operation) -> Result<AdapterResponse, ClientError> {
        if self.base.scheme() != "https" {
            return Err(ClientError::Url);
        }
        let host = self.base.host_str().ok_or(ClientError::Url)?.to_owned();
        let port = self.base.port_or_known_default().ok_or(ClientError::Url)?;
        let authority = normalize_authority("https", &host, port).map_err(|_| ClientError::Url)?;
        let first = self.resolver.lookup(&host, port).await?;
        check_all(&first)?;
        let second = self.resolver.lookup(&host, port).await?;
        check_all(&second)?;
        if first != second {
            return Err(ClientError::Rebinding);
        }
        let addr = *first.first().ok_or(ClientError::Transport)?;
        self.dials.fetch_add(1, Ordering::SeqCst);
        let stream = tokio::time::timeout(TIMEOUT, self.dial.connect(addr))
            .await
            .map_err(|_| ClientError::Timeout)??;
        let host_header = host_header(&host, port, true);
        https_exchange(
            stream,
            &host,
            self.tls.clone(),
            &self.key,
            &operation,
            &authority,
            &host_header,
        )
        .await
    }
}

impl<R: Resolve + 'static, D: Dial + 'static> AdapterCall for ProductionClient<R, D> {
    fn execute<'a>(
        &'a self,
        operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        Box::pin(self.execute(operation))
    }
}

fn default_roots() -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    roots
}

fn check_all(addrs: &[SocketAddr]) -> Result<(), ClientError> {
    if addrs.is_empty() || addrs.iter().any(|addr| !crate::address_allowed(addr.ip())) {
        Err(ClientError::Blocked)
    } else {
        Ok(())
    }
}

async fn https_exchange(
    stream: TcpStream,
    host: &str,
    config: Arc<ClientConfig>,
    key: &SigningKey,
    operation: &Operation,
    authority: &str,
    host_header: &str,
) -> Result<AdapterResponse, ClientError> {
    let server_name = ServerName::try_from(host.to_owned()).map_err(|_| ClientError::Tls)?;
    let tls = TlsConnector::from(config)
        .connect(server_name, stream)
        .await
        .map_err(|_| ClientError::Tls)?;
    send_signed(tls, key, operation, authority, host_header).await
}

pub async fn send_signed<IO>(
    io: IO,
    key: &SigningKey,
    operation: &Operation,
    authority: &str,
    host_header: &str,
) -> Result<AdapterResponse, ClientError>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ClientError::Transport)?
        .as_secs() as i64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let idempotency_key = operation.idempotency_key.as_deref().unwrap_or("");
    let headers = sign(
        &key.secret,
        &SignInput {
            key_id: &key.id,
            issued_at: now,
            expires_at: now + adapter_protocol::MAX_LIFETIME_SECS,
            nonce: &nonce,
            actor: &operation.actor,
            capability: &operation.capability,
            method: &operation.method,
            authority,
            path_and_query: &operation.path_and_query,
            body: &operation.body,
            idempotency_key,
        },
    )
    .map_err(|_| ClientError::Transport)?;
    let request = build_request(operation, host_header, &headers)?;
    let (status, body, redirect) = tokio::time::timeout(TIMEOUT, exchange(io, request))
        .await
        .map_err(|_| ClientError::Timeout)??;
    if redirect {
        return Err(ClientError::Redirect);
    }
    Ok(AdapterResponse { status, body })
}

pub async fn exchange<IO>(
    io: IO,
    request: Request<Full<Bytes>>,
) -> Result<(u16, Vec<u8>, bool), ClientError>
where
    IO: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let io = TokioIo::new(io);
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|_| ClientError::Transport)?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let response = sender
        .send_request(request)
        .await
        .map_err(|_| ClientError::Transport)?;
    let status = response.status();
    if status.is_redirection() {
        return Ok((status.as_u16(), Vec::new(), true));
    }
    let limited = http_body_util::Limited::new(response.into_body(), MAX_RESPONSE_BYTES);
    let bytes = limited
        .collect()
        .await
        .map_err(|_| ClientError::TooLarge)?
        .to_bytes();
    Ok((status.as_u16(), bytes.to_vec(), false))
}

fn build_request(
    operation: &Operation,
    host_header: &str,
    headers: &SignedHeaders,
) -> Result<Request<Full<Bytes>>, ClientError> {
    let content_type = operation
        .extra_headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.as_str())
        .unwrap_or("application/json");
    let mut builder = Request::builder()
        .method(operation.method.as_str())
        .uri(operation.path_and_query.as_str())
        .header("host", host_header)
        .header("content-type", content_type)
        .header("ua-key-id", &headers.key_id)
        .header("ua-actor", &headers.actor)
        .header("ua-capability", &headers.capability)
        .header("ua-nonce", &headers.nonce)
        .header("ua-issued-at", headers.issued_at.to_string())
        .header("ua-expires-at", headers.expires_at.to_string())
        .header("ua-content-sha256", &headers.content_sha256)
        .header("ua-signature", &headers.signature);
    if let Some(key) = &operation.idempotency_key {
        builder = builder.header("idempotency-key", key);
    }
    for (name, value) in &operation.extra_headers {
        if name.eq_ignore_ascii_case("content-type") {
            continue;
        }
        builder = builder.header(name, value);
    }
    builder
        .body(Full::new(Bytes::from(operation.body.clone())))
        .map_err(|_| ClientError::Transport)
}

fn host_header(host: &str, port: u16, https: bool) -> String {
    let default = if https { 443 } else { 80 };
    if port == default {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

pub struct ScriptedDial {
    pub hits: AtomicUsize,
    payload: String,
}

impl ScriptedDial {
    pub fn redirect() -> Self {
        Self {
            hits: AtomicUsize::new(0),
            payload: "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1/secret\r\ncontent-length: 0\r\n\r\n".into(),
        }
    }

    pub async fn open(&self) -> tokio::io::DuplexStream {
        self.hits.fetch_add(1, Ordering::SeqCst);
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let payload = self.payload.clone();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0_u8; 8192];
            let _ = server.read(&mut buf).await;
            let _ = server.write_all(payload.as_bytes()).await;
        });
        client
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn key() -> SigningKey {
        SigningKey {
            id: "k".into(),
            secret: vec![0x11; 32],
            not_before: 0,
            not_after: i64::MAX,
        }
    }

    fn addr(octets: [u8; 4]) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::from(octets), 443))
    }

    fn read_op() -> Operation {
        Operation {
            method: "GET".into(),
            path_and_query: "/v1/pages".into(),
            body: Vec::new(),
            actor: "demo-owner".into(),
            capability: "page.read".into(),
            idempotency_key: None,
            extra_headers: Vec::new(),
        }
    }

    #[tokio::test]
    async fn ua_n04_private_ranges_do_not_dial() {
        for ip in [
            [127, 0, 0, 1],
            [10, 0, 0, 8],
            [169, 254, 169, 254],
            [100, 64, 0, 1],
            [192, 0, 2, 1],
            [198, 18, 0, 1],
            [240, 0, 0, 1],
        ] {
            let resolver = SeqResolver::new(vec![vec![addr(ip)], vec![addr(ip)]]);
            let client = ProductionClient::new("https://adapter.example", resolver, key()).unwrap();
            let err = client.execute(read_op()).await.unwrap_err();
            assert!(matches!(err, ClientError::Blocked), "{err}");
            assert_eq!(client.dials(), 0);
        }
    }

    #[tokio::test]
    async fn ua_n04_mixed_dns_answer_does_not_dial() {
        let resolver = SeqResolver::new(vec![
            vec![addr([8, 8, 8, 8]), addr([100, 64, 0, 1])],
            vec![addr([8, 8, 8, 8]), addr([100, 64, 0, 1])],
        ]);
        let client = ProductionClient::new("https://adapter.example", resolver, key()).unwrap();
        let err = client.execute(read_op()).await.unwrap_err();
        assert!(matches!(err, ClientError::Blocked), "{err}");
        assert_eq!(client.dials(), 0);
    }

    #[tokio::test]
    async fn ua_n04_rebinding_does_not_dial() {
        let resolver = SeqResolver::new(vec![vec![addr([8, 8, 8, 8])], vec![addr([1, 1, 1, 1])]]);
        let client = ProductionClient::new("https://adapter.example", resolver, key()).unwrap();
        let err = client.execute(read_op()).await.unwrap_err();
        assert!(matches!(err, ClientError::Rebinding));
        assert_eq!(client.dials(), 0);
    }

    #[tokio::test]
    async fn ua_n04_redirect_is_not_followed() {
        let dial = ScriptedDial::redirect();
        let stream = dial.open().await;
        let err = send_signed(
            stream,
            &key(),
            &read_op(),
            "https://adapter.example:443",
            "adapter.example",
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ClientError::Redirect));
        assert_eq!(dial.hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn ua_n11_system_resolver_rejects_loopback_url() {
        let client = ProductionClient::new("https://127.0.0.1:9", SystemResolver, key()).unwrap();
        let err = client.execute(read_op()).await.unwrap_err();
        assert!(matches!(err, ClientError::Blocked));
        assert_eq!(client.dials(), 0);
    }

    #[tokio::test]
    async fn http_production_url_is_rejected() {
        match ProductionClient::new("http://8.8.8.8", SeqResolver::new(vec![]), key()) {
            Err(ClientError::Url) => {}
            Err(err) => panic!("unexpected {err}"),
            Ok(_) => panic!("http url was accepted"),
        }
    }

    #[tokio::test]
    async fn ua_n04_loopback_listener_receives_no_connection() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = hits.clone();
        tokio::spawn(async move {
            loop {
                if listener.accept().await.is_ok() {
                    hits_task.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        let client =
            ProductionClient::new(&format!("https://{local}"), SystemResolver, key()).unwrap();
        let err = client.execute(read_op()).await.unwrap_err();
        assert!(matches!(err, ClientError::Blocked), "{err}");
        assert_eq!(client.dials(), 0);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "UA-N04 private listener saw a dial"
        );
    }

    struct LocalCert {
        roots: rustls::RootCertStore,
        server: Arc<rustls::ServerConfig>,
    }

    fn local_cert(name: &str) -> LocalCert {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let server_key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
        params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        params.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
        let cert = params.signed_by(&server_key, &ca, &ca_key).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(ca.der().clone()).unwrap();
        let server = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(server_key.serialize_der().into()),
            )
            .unwrap();
        LocalCert {
            roots,
            server: Arc::new(server),
        }
    }

    async fn serve_tls(
        config: Arc<rustls::ServerConfig>,
        response: &'static [u8],
    ) -> (SocketAddr, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let saw_signature = Arc::new(AtomicUsize::new(0));
        let flag = saw_signature.clone();
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(config);
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let Ok(mut tls) = acceptor.accept(tcp).await else {
                return;
            };
            let mut buf = vec![0_u8; 8192];
            let Ok(n) = tls.read(&mut buf).await else {
                return;
            };
            if buf[..n].windows(12).any(|window| window == b"ua-signature") {
                flag.fetch_add(1, Ordering::SeqCst);
            }
            let _ = tls.write_all(response).await;
        });
        (local, saw_signature)
    }

    async fn pinned_https(
        name: &str,
        roots: rustls::RootCertStore,
        local: SocketAddr,
    ) -> Result<AdapterResponse, ClientError> {
        let shared = Arc::new(Mutex::new(Vec::<SocketAddr>::new()));
        let dial = SharedDial {
            requested: shared.clone(),
            local,
        };
        let resolver = SeqResolver::new(vec![vec![addr([8, 8, 8, 8])], vec![addr([8, 8, 8, 8])]]);
        let client = ProductionClient::with_transport(
            &format!("https://{name}"),
            resolver,
            dial,
            key(),
            roots,
        )
        .unwrap();
        let result = client.execute(read_op()).await;
        let dialed = shared.lock().await.clone();
        assert_eq!(dialed, vec![addr([8, 8, 8, 8])]);
        assert_eq!(client.dials(), 1);
        result
    }

    struct SharedDial {
        requested: Arc<Mutex<Vec<SocketAddr>>>,
        local: SocketAddr,
    }

    impl Dial for SharedDial {
        fn connect<'a>(&'a self, addr: SocketAddr) -> BoxFut<'a, Result<TcpStream, ClientError>> {
            Box::pin(async move {
                self.requested.lock().await.push(addr);
                TcpStream::connect(self.local)
                    .await
                    .map_err(|_| ClientError::Transport)
            })
        }
    }

    #[tokio::test]
    async fn https_verifies_a_matching_local_certificate() {
        let material = local_cert("fixture.example");
        let (local, saw) = serve_tls(
            material.server,
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
        )
        .await;
        let response = pinned_https("fixture.example", material.roots, local)
            .await
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"ok");
        assert_eq!(saw.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn https_rejects_hostname_mismatch_before_the_request() {
        let material = local_cert("fixture.example");
        let (local, saw) = serve_tls(
            material.server,
            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
        )
        .await;
        let err = pinned_https("other.example", material.roots, local)
            .await
            .unwrap_err();
        assert!(matches!(err, ClientError::Tls), "{err}");
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(saw.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn https_rejects_an_untrusted_certificate_before_the_request() {
        let material = local_cert("fixture.example");
        let (local, saw) = serve_tls(
            material.server,
            b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
        )
        .await;
        let other = local_cert("fixture.example");
        let err = pinned_https("fixture.example", other.roots, local)
            .await
            .unwrap_err();
        assert!(matches!(err, ClientError::Tls), "{err}");
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(saw.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn https_redirect_is_not_followed() {
        let material = local_cert("fixture.example");
        let (local, _) = serve_tls(
            material.server,
            b"HTTP/1.1 302 Found\r\nlocation: https://127.0.0.1/secret\r\ncontent-length: 0\r\n\r\n",
        )
        .await;
        let err = pinned_https("fixture.example", material.roots, local)
            .await
            .unwrap_err();
        assert!(matches!(err, ClientError::Redirect), "{err}");
    }
}
