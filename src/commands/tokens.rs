//! `tokens`: what service accounts log in with.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    CreateServiceTokenRequest, DeleteServiceTokenRequest, ListServiceTokensRequest,
    ListServiceTokensResponse,
};
use jiff::{Span, ZonedDateTime};

use crate::ask;
use crate::commands::service_accounts::find;
use crate::error::{Failure, Result};
use crate::output::{Output, note, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the tokens of a service account, without the tokens themselves.
    List {
        /// Its name or its id.
        account: String,
    },
    /// Create a token for a service account, and show it once.
    Create {
        /// Its name or its id.
        account: String,
        /// When it stops working, such as 90d or 1y. Without it, it works until it is
        /// revoked.
        #[arg(long, value_name = "DURATION")]
        expires_in: Option<Span>,
    },
    /// Revoke a token: it stops working at once.
    Revoke {
        /// Its id, which `list` shows.
        id: u64,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List { account } => list(&account, client, output).await,
        Command::Create {
            account,
            expires_in,
        } => {
            let expires_us = expires_in.map(expiry).transpose()?;
            let request = CreateServiceTokenRequest {
                account: find(client, &account).await?.id,
                expires_us,
            };
            let answer = client.api().create_service_token(request).await?;
            if !output.is_json() {
                note(format_args!(
                    "This token of {account} is not shown again. Whoever has it can log in."
                ));
            }
            output.show(&answer, || answer.secret.clone())
        }
        Command::Revoke { id, yes } => {
            let question = format!("Revoke the token {id}? What uses it can no longer log in.");
            ask::before_removing(&question, yes)?;
            let request = DeleteServiceTokenRequest { id };
            let answer = client.api().delete_service_token(request).await?;
            output.show(&answer, || format!("The token {id} is revoked."))
        }
    }
}

fn expiry(after: Span) -> Result<i64> {
    let now = ZonedDateTime::now();
    let end = now.checked_add(after).ok().filter(|end| *end > now);
    let end = end.ok_or_else(|| Failure::new("--expires-in is not a time from now on"))?;
    Ok(end.timestamp().as_microsecond())
}

async fn list(name: &str, client: &Client, output: &Output) -> Result<()> {
    let mut pages = client.api().pages(ListServiceTokensRequest {
        account: find(client, name).await?.id,
        ..Default::default()
    });
    let mut answer = ListServiceTokensResponse::default();
    while let Some(page) = pages.next().await? {
        answer.tokens.extend(page.tokens);
    }
    output.show(&answer, || {
        let rows = answer.tokens.iter().map(|token| {
            let end = token.expires_us.map_or_else(|| "never".to_owned(), time);
            [token.id.to_string(), time(token.created_us), end]
        });
        table(["ID", "CREATED", "EXPIRES"], rows, "It has no tokens.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_ends_from_now_on() {
        let after = |text: &str| expiry(text.parse().expect("a duration"));
        let day = 24 * 60 * 60 * 1_000_000;
        let (one, ninety) = (after("1d").expect("good"), after("90d").expect("good"));
        // An hour more or less when the clocks change.
        assert!((ninety - one - 89 * day).abs() < day / 12);
        assert!(after("-1d").is_err());
        assert!(after("0d").is_err());
    }
}
