//! `users`: the people who log in.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{CreateUserRequest, ResetPasswordRequest, UpdateUserRequest};

use crate::ask::Passwords;
use crate::commands::accounts::{all_users, new_roles, state, user};
use crate::commands::roles;
use crate::error::{Failure, Result};
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the users, also those that are not active.
    List,
    /// Create a user. The password is only good to choose another.
    Create {
        /// The email that they log in with.
        email: String,
        /// Their name.
        #[arg(long)]
        name: String,
        /// A role, such as operator. It may be given many times.
        #[arg(long = "role", required = true, value_name = "ROLE")]
        roles: Vec<String>,
        /// Read the password from the standard input.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Change a user. What is not given stays.
    Update {
        /// Their email or their id.
        user: String,
        /// Their new name.
        #[arg(long)]
        name: Option<String>,
        /// The new email that they log in with.
        #[arg(long)]
        email: Option<String>,
        /// All the roles from now on. It may be given many times.
        #[arg(long = "role", value_name = "ROLE")]
        roles: Vec<String>,
    },
    /// Let a user log in again.
    Activate {
        /// Their email or their id.
        user: String,
    },
    /// Keep a user from logging in, and log them out everywhere. Users are never
    /// removed, so that the audit trail always says who did what.
    Deactivate {
        /// Their email or their id.
        user: String,
    },
    /// Give a user another password, only good to choose their own, and log them
    /// out everywhere.
    ResetPassword {
        /// Their email or their id.
        user: String,
        /// Read the password from the standard input.
        #[arg(long)]
        password_stdin: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Create {
            email,
            name,
            roles,
            password_stdin,
        } => {
            let roles = roles::read(client, &roles).await?;
            let password = Passwords::new(password_stdin)?.new_one("Their first password")?;
            let request = CreateUserRequest {
                name,
                email: email.clone(),
                roles,
                password,
            };
            let answer = client.api().create_user(request).await?;
            output.show(&answer, || {
                format!("{email} can log in, and must choose another password.")
            })
        }
        Command::Update {
            user,
            name,
            email,
            roles,
        } => {
            if name.is_none() && email.is_none() && roles.is_empty() {
                return Err(Failure::new("say what to change"));
            }
            let change = UpdateUserRequest {
                name,
                email,
                roles: new_roles(client, &roles).await?,
                ..Default::default()
            };
            update(&user, change, "Changed.", client, output).await
        }
        Command::Activate { user } => {
            let change = UpdateUserRequest {
                active: Some(true),
                ..Default::default()
            };
            update(&user, change, "They can log in.", client, output).await
        }
        Command::Deactivate { user } => {
            let change = UpdateUserRequest {
                active: Some(false),
                ..Default::default()
            };
            update(&user, change, "They can no longer log in.", client, output).await
        }
        Command::ResetPassword {
            user: name,
            password_stdin,
        } => {
            let id = user(client, &name).await?.id;
            let password = Passwords::new(password_stdin)?.new_one("Their new password")?;
            let request = ResetPasswordRequest { id, password };
            let answer = client.api().reset_password(request).await?;
            output.show(&answer, || {
                format!("{name} must choose another password when they log in.")
            })
        }
    }
}

async fn update(
    name: &str,
    change: UpdateUserRequest,
    done: &str,
    client: &Client,
    output: &Output,
) -> Result<()> {
    let id = user(client, name).await?.id;
    let answer = client.api().update_user(UpdateUserRequest { id, ..change });
    output.show(&answer.await?, || done.to_owned())
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all_users(client).await?;
    let roles = if output.is_json() {
        Vec::new()
    } else {
        roles::all(client).await?.roles
    };
    output.show(&answer, || {
        let rows = answer.users.iter().map(|user| {
            let roles = roles::names(&user.roles, &roles);
            let (name, email) = (user.name.clone(), user.email.clone());
            [user.id.to_string(), name, email, roles, state(user.active)]
        });
        table(
            ["ID", "NAME", "EMAIL", "ROLES", "STATE"],
            rows,
            "There are no users.",
        )
    })
}
