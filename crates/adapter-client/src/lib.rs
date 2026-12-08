mod http;
mod policy;

pub use http::{
    exchange, fixture_dial_linked, AdapterResponse, ClientError, Operation, ProductionClient,
    ScriptedDial, SeqResolver, SystemResolver,
};
pub use policy::address_allowed;

#[cfg(all(feature = "test-resolver", debug_assertions))]
mod fixture;
#[cfg(all(feature = "test-resolver", debug_assertions))]
pub use fixture::FixtureClient;

use std::future::Future;
use std::pin::Pin;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait AdapterCall: Send + Sync {
    fn execute<'a>(
        &'a self,
        operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>>;
}
