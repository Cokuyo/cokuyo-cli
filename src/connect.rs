//! Connecting to the server of the context in use, or as a program.

use cokuyo::{Client, ClientBuilder, Error, Fingerprint, Login};

use crate::contexts::{Context, Contexts, Home, normal_address, variable};
use crate::error::{Failure, Result};
use crate::sessions::Kept;

/// Who asks for something, and where.
pub(crate) enum Who {
    /// The person of a context.
    Person { name: String, context: Context },
    /// The program whose token is in `COKUYO_TOKEN`.
    Program {
        address: String,
        token: String,
        key: Option<Fingerprint>,
    },
}

impl Who {
    /// The program, when there is a token, or the person of a context.
    pub(crate) fn find(context: Option<&str>, home: &Home) -> Result<Self> {
        if let Some(token) = variable("COKUYO_TOKEN")? {
            return Self::program(token, context);
        }
        let contexts = Contexts::load(home)?;
        let (name, context) = contexts.choose(context)?;
        Ok(Self::Person {
            name: name.to_owned(),
            context: context.clone(),
        })
    }

    fn program(token: String, context: Option<&str>) -> Result<Self> {
        if context.is_some() {
            let why = "COKUYO_TOKEN is set, so there is no context; remove one of them";
            return Err(Failure::new(why));
        }
        let address = variable("COKUYO_ADDRESS")?.ok_or_else(|| {
            Failure::new("COKUYO_TOKEN is set, and COKUYO_ADDRESS, with the server, is missing")
        })?;
        let key = variable("COKUYO_KEY")?.map(|key| {
            read_key(&key).map_err(|error| Failure::new(format_args!("COKUYO_KEY: {error}")))
        });
        Ok(Self::Program {
            address: normal_address(&address),
            token,
            key: key.transpose()?,
        })
    }

    pub(crate) fn address(&self) -> &str {
        match self {
            Self::Person { context, .. } => &context.address,
            Self::Program { address, .. } => address,
        }
    }

    pub(crate) async fn connect(&self, home: &Home) -> Result<Client> {
        let (builder, login) = match self {
            Self::Person { name, context } => {
                let kept = Kept::new(home, name, &context.address, context.session);
                (builder(context)?, Login::kept_in(kept))
            }
            Self::Program {
                address,
                token,
                key,
            } => {
                let builder = Client::builder(address).is_cli();
                let builder = match key {
                    Some(key) => builder.trust_key(*key),
                    None => builder,
                };
                (builder, Login::service_token(token))
            }
        };
        Ok(builder.connect(login).await?)
    }

    /// Says what to do about an error, when it has to do with who asks.
    pub(crate) fn explain(&self, failure: Failure) -> Failure {
        let Failure::Sdk(error) = failure else {
            return failure;
        };
        match (self, error) {
            (Self::Person { name, context }, error) => in_context(name, context, error),
            (Self::Program { key: None, .. }, error @ Error::Untrusted(_)) => {
                Failure::new(format_args!(
                    "{error}. If it is the one that `cokuyo-server init` showed, set it in \
                     COKUYO_KEY"
                ))
            }
            (Self::Program { key: Some(_), .. }, Error::Untrusted(now)) => Failure::new(
                format_args!("the server has another key than that of COKUYO_KEY: {now}"),
            ),
            (Self::Program { .. }, error) => error.into(),
        }
    }
}

pub(crate) fn builder(context: &Context) -> Result<ClientBuilder> {
    let builder = Client::builder(&context.address).is_cli();
    Ok(match &context.key {
        Some(key) => builder.trust_key(read_key(key)?),
        None => builder,
    })
}

pub(crate) fn read_key(text: &str) -> std::result::Result<Fingerprint, Error> {
    text.trim().parse()
}

fn in_context(name: &str, context: &Context, error: Error) -> Failure {
    let address = &context.address;
    match (error, &context.key) {
        (Error::SessionEnded(_), _) => Failure::new(format_args!(
            "the session of {} at {address} has ended; use `cokuyo login {address}`",
            context.email
        )),
        (Error::Untrusted(now), Some(before)) => key_changed(address, name, before, now),
        (Error::Untrusted(_), None) => Failure::new(format_args!(
            "this computer no longer trusts the certificate of {address}; to trust its key \
             instead, use `cokuyo login {address}`"
        )),
        (error, _) => error.into(),
    }
}

/// Somebody may be in the way, so it is not asked whether to go on.
pub(crate) fn key_changed(address: &str, name: &str, before: &str, now: Fingerprint) -> Failure {
    Failure::new(format_args!(
        "the key of {address} has changed, and somebody may be pretending to be it\n  \
         before: {before}\n  now:    {now}\n\
         If the server was installed again, compare it with what `cokuyo-server init` showed, \
         and then use `cokuyo context remove {name}` and log in again"
    ))
}
