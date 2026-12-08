use crate::http::{send_signed, AdapterResponse, ClientError, Operation};
use crate::{AdapterCall, BoxFut};
use adapter_protocol::{normalize_authority, SigningKey};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpStream;

#[used]
pub static SENTINEL: [u8; 31] = *b"UA1_TEST_RESOLVER_SENTINEL_9f3a";

pub struct FixtureClient {
    allowed: SocketAddr,
    key: Arc<SigningKey>,
    authority: Option<String>,
}

impl FixtureClient {
    pub fn new(allowed: SocketAddr, key: SigningKey) -> Result<Self, ClientError> {
        if !allowed.ip().is_loopback() {
            return Err(ClientError::Blocked);
        }
        let _kept = SENTINEL[0];
        Ok(Self {
            allowed,
            key: Arc::new(key),
            authority: None,
        })
    }

    /// Sign with a fixed authority while still dialing the loopback socket.
    /// Debug builds use this to reach a local adapter whose configured origin
    /// is the public https name, not the dialed address.
    pub fn with_authority(mut self, authority: String) -> Self {
        self.authority = Some(authority);
        self
    }

    pub async fn execute(&self, operation: Operation) -> Result<AdapterResponse, ClientError> {
        let stream = TcpStream::connect(self.allowed)
            .await
            .map_err(|_| ClientError::Transport)?;
        let authority = if let Some(authority) = &self.authority {
            authority.clone()
        } else {
            normalize_authority("http", &self.allowed.ip().to_string(), self.allowed.port())
                .map_err(|_| ClientError::Url)?
        };
        let host = format!("{}", self.allowed);
        send_signed(stream, &self.key, &operation, &authority, &host).await
    }
}

impl AdapterCall for FixtureClient {
    fn execute<'a>(
        &'a self,
        operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        Box::pin(self.execute(operation))
    }
}
