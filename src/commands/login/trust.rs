//! Which servers a login trusts.

use cokuyo::{Client, ClientBuilder, Error, Fingerprint};

use crate::ask;
use crate::connect::{key_changed, read_key};
use crate::contexts::Contexts;
use crate::error::{Failure, Result};
use crate::output::note;

/// A server where somebody logs in, and the key that it should have.
pub(super) struct Server {
    pub(super) address: String,
    /// The one to trust, when the certificate alone is not enough.
    pub(super) key: Option<Fingerprint>,
    /// The one that `--key` says.
    given: Option<Fingerprint>,
    /// The one that a context already trusts, with its name.
    known: Option<(String, String)>,
}

impl Server {
    pub(super) fn new(
        address: String,
        given: Option<Fingerprint>,
        contexts: &Contexts,
    ) -> Result<Self> {
        // Another user of the same server has already trusted its key.
        let known = contexts.contexts.iter().find_map(|(name, context)| {
            let key = context.key.clone().filter(|_| context.address == address)?;
            Some((name.clone(), key))
        });
        let key = match (&given, &known) {
            (None, Some((_, known))) => Some(read_key(known)?),
            _ => given,
        };
        Ok(Self {
            address,
            key,
            given,
            known,
        })
    }

    pub(super) fn builder(&self) -> ClientBuilder {
        let builder = Client::builder(&self.address).is_cli();
        match self.key {
            Some(key) => builder.trust_key(key),
            None => builder,
        }
    }

    /// Does something for the first time with the server, which is done again if the person
    /// trusts a key that nobody knew.
    pub(super) async fn first<T>(
        &mut self,
        action: impl AsyncFn(ClientBuilder) -> std::result::Result<T, Error>,
    ) -> Result<std::result::Result<T, Error>> {
        match action(self.builder()).await {
            Err(Error::Untrusted(now)) => {
                self.trust(now)?;
                Ok(action(self.builder()).await)
            }
            done => Ok(done),
        }
    }

    /// Asks whether to trust a server that is seen for the first time.
    fn trust(&mut self, now: Fingerprint) -> Result<()> {
        let address = &self.address;
        if let Some(given) = self.given {
            return Err(Failure::new(format_args!(
                "{address} has another key\n  given: {given}\n  now:   {now}"
            )));
        }
        if let Some((name, before)) = &self.known {
            return Err(key_changed(address, name, before, now));
        }
        let what = format!(
            "This computer does not trust the certificate of {address}. The fingerprint of its \
             key is\n  {now}"
        );
        if !ask::is_somebody_there() {
            return Err(Failure::new(format_args!(
                "{what}\nIf it is the one that `cokuyo-server init` showed, give it with --key"
            )));
        }
        note(what);
        note(
            "It should be the one that `cokuyo-server init` showed, and the process log of the \
             server.",
        );
        if ask::is_sure("Do you trust it?")? {
            self.key = Some(now);
            return Ok(());
        }
        Err(Failure::new(
            "the server is not trusted, and nothing of yours was sent to it",
        ))
    }
}
