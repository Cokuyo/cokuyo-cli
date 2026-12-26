//! `users`: the people who log in.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    CreateUserRequest, DeleteUserSecondFactorRequest, Invitation, InviteUserRequest,
    ResetPasswordRequest, UpdateUserRequest, User,
};

use crate::ask::{self, Passwords};
use crate::commands::accounts::{all_users, new_roles, state, user};
use crate::commands::roles;
use crate::error::{Failure, Result};
use crate::output::{Output, plain, table, time};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the users, also those that are not active.
    List,
    /// Create a user. With `--invite` they choose how to log in; without it, you give them a
    /// password that is only good to choose another.
    Create {
        /// The email that they log in with.
        email: String,
        /// Their name.
        #[arg(long)]
        name: String,
        /// A role, such as operator. It may be given many times.
        #[arg(long = "role", required = true, value_name = "ROLE")]
        roles: Vec<String>,
        /// Send them an invitation, or show its link when the server sends no emails.
        #[arg(long, conflicts_with = "password_stdin")]
        invite: bool,
        /// The language of the invitation, such as es. It is that of the tenant if it is not
        /// given.
        #[arg(long, requires = "invite")]
        language: Option<String>,
        /// Read the password from the standard input.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Invite again a user who has not logged in yet. The invitation before no longer works.
    Invite {
        /// Their email or their id.
        user: String,
        /// The language of the invitation, such as es. It is that of the tenant if it is not
        /// given.
        #[arg(long)]
        language: Option<String>,
    },
    /// Remove the second factor of a user who lost their phone and their recovery codes.
    RemoveSecondFactor {
        /// Their email or their id.
        user: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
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
            invite,
            language,
            password_stdin,
        } => {
            let roles = roles::read(client, &roles).await?;
            let password = if invite {
                String::new()
            } else {
                Passwords::new(password_stdin)?.new_one("Their first password")?
            };
            let request = CreateUserRequest {
                name,
                email: email.clone(),
                roles,
                password,
                language: language.unwrap_or_default(),
            };
            let answer = client.api().create_user(request).await?;
            output.show(&answer, || match &answer.invitation {
                Some(invitation) => told(&email, invitation),
                None => format!("{email} can log in, and must choose another password."),
            })
        }
        Command::Invite {
            user: name,
            language,
        } => {
            let user = user(client, &name).await?;
            let request = InviteUserRequest {
                id: user.id,
                language: language.unwrap_or_default(),
            };
            let answer = client.api().invite_user(request).await?;
            output.show(&answer, || {
                let invitation = answer.invitation.clone().unwrap_or_default();
                told(&user.email, &invitation)
            })
        }
        Command::RemoveSecondFactor { user: name, yes } => {
            let user = user(client, &name).await?;
            ask::before_removing(&format!("Remove the second factor of {}?", user.email), yes)?;
            let request = DeleteUserSecondFactorRequest { id: user.id };
            let answer = client.api().delete_user_second_factor(request).await?;
            output.show(&answer, || {
                format!("{} logs in with the password alone.", user.email)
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

/// What became of an invitation.
fn told(email: &str, invitation: &Invitation) -> String {
    let until = time(invitation.expires_us);
    if invitation.sent {
        return format!("An invitation was sent to {email}. It works until {until}.");
    }
    let why = if invitation.problem.is_empty() {
        "The server sends no emails".to_owned()
    } else {
        format!(
            "The email could not be sent: {}",
            plain(&invitation.problem)
        )
    };
    format!(
        "{why}. Give this link to {email}, and to nobody else. It works once, until {until}, and \
         is not shown again.\n{}",
        invitation.link
    )
}

/// Whether they log in, and how.
fn state_of(user: &User) -> String {
    let has_a_way_in = user.has_password || !user.providers.is_empty();
    match (user.active, has_a_way_in, user.has_second_factor) {
        (true, false, _) => "invited".to_owned(),
        (true, true, true) => "active, with second factor".to_owned(),
        _ => state(user.active),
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
            [user.id.to_string(), name, email, roles, state_of(user)]
        });
        table(
            ["ID", "NAME", "EMAIL", "ROLES", "STATE"],
            rows,
            "There are no users.",
        )
    })
}
