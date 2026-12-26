//! The commands, one module for each group.

mod accounts;
mod alarms;
mod audit;
mod backups;
mod context;
mod definitions;
mod download;
mod events;
mod gateways;
mod graphics;
mod history;
mod integrations;
mod login;
mod namespace;
mod notification_groups;
mod notifications;
mod notifiers;
mod profiles;
mod providers;
mod roles;
mod screens;
mod service_accounts;
mod status;
mod tenant;
mod tokens;
mod told;
mod users;
mod values;
mod views;

use clap::{Parser, Subcommand};
use cokuyo::Client;

use crate::connect::Who;
use crate::contexts::Home;
use crate::error::Result;
use crate::output::{Format, Output};

/// Work with a Cokuyo server: its variables, its tree, its users and its settings.
#[derive(Debug, Parser)]
#[command(
    name = "cokuyo",
    version,
    max_term_width = 100,
    after_help = "In a script, log in as a program with the variables COKUYO_ADDRESS, \
                  COKUYO_TOKEN and, if the certificate of the server is not trusted, COKUYO_KEY, \
                  the fingerprint of its key."
)]
pub(crate) struct Arguments {
    /// How the result is written.
    #[arg(short, long, global = true, value_enum, default_value_t)]
    pub(crate) output: Format,
    /// Use this context instead of the current one.
    #[arg(long, global = true, value_name = "NAME")]
    context: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Log in to a server, and use it from now on.
    Login(login::Login),
    /// End the session at a server.
    Logout,
    /// Show who is logged in, where, and what they may do.
    Whoami,
    /// Show how the server is: its disk, its log, its history, its integrations and its
    /// gateways. It needs to see all the variables.
    Status,
    /// Change your password. Your other sessions end.
    Password(login::Password),
    /// The servers where you logged in, and the one in use.
    Context {
        #[command(subcommand)]
        command: Option<context::Command>,
    },
    /// Read, write and watch variables.
    #[command(subcommand)]
    Values(values::Command),
    /// Show and download what variables had in the past.
    History(history::History),
    /// Search and download what happened in the plant: alarms, the server itself, and who
    /// did what.
    Events(events::Events),
    /// The alarms that need attention: show, acknowledge and shelve them.
    #[command(subcommand)]
    Alarms(alarms::Command),
    /// Who is told of the alarms and when: the notification rules, which are defined in a
    /// file with the notifiers and the groups.
    #[command(subcommand)]
    Notifications(notifications::Command),
    /// What the alarms are told through, such as the mail server of the company.
    /// `notifications apply` creates them.
    #[command(subcommand)]
    Notifiers(notifiers::Command),
    /// Users who are told of the alarms together, such as those of a shift.
    /// `notifications apply` creates them.
    #[command(subcommand)]
    NotificationGroups(notification_groups::Command),
    /// Who did what: writes, changes of the configuration and logins. `audit verify`
    /// checks that nobody changed it.
    Audit(audit::Audit),
    /// Show and change the tree of folders and variables.
    #[command(subcommand)]
    Namespace(namespace::Command),
    /// What connects variables to devices and other systems, or computes them.
    #[command(subcommand)]
    Integrations(integrations::Command),
    /// The small computers that run integrations at a plant that is far from the server.
    #[command(subcommand)]
    Gateways(gateways::Command),
    /// How the raw values of devices become those of variables. `integrations apply`
    /// creates them.
    #[command(subcommand)]
    Profiles(profiles::Command),
    /// What the operators see of the plant: its views, which are drawn in the web app and
    /// can go from one server to another in a file.
    #[command(subcommand)]
    Views(views::Command),
    /// The images and the symbols that the views show.
    #[command(subcommand)]
    Graphics(graphics::Command),
    /// The settings of the whole tenant, and taking it from one server to another.
    #[command(subcommand)]
    Tenant(tenant::Command),
    /// The backups that the server keeps.
    #[command(subcommand)]
    Backups(backups::Command),
    /// The people who log in.
    #[command(subcommand)]
    Users(users::Command),
    /// The providers with whose accounts people can log in, such as Google or Microsoft.
    #[command(subcommand)]
    Providers(providers::Command),
    /// The control room screens, which operators take with their PIN.
    #[command(subcommand)]
    Screens(screens::Command),
    /// The roles, which say what each account may do.
    #[command(subcommand)]
    Roles(roles::Command),
    /// The accounts of programs.
    #[command(subcommand)]
    ServiceAccounts(service_accounts::Command),
    /// The tokens with which service accounts log in.
    #[command(subcommand)]
    Tokens(tokens::Command),
}

pub(crate) async fn run(arguments: Arguments, output: &Output) -> Result<()> {
    let context = arguments.context.as_deref();
    let command = match arguments.command {
        Command::Login(login) => return login::login(login, context, output).await,
        Command::Context { command } => return context::run(command, output).await,
        command => command,
    };
    let home = Home::find()?;
    let who = Who::find(context, &home)?;
    let done = match who.connect(&home).await {
        Ok(client) => ask(command, &who, &client, output).await,
        Err(failure) => Err(failure),
    };
    done.map_err(|failure| who.explain(failure))
}

/// The commands that ask something to the server.
async fn ask(command: Command, who: &Who, client: &Client, output: &Output) -> Result<()> {
    match command {
        // They connect by themselves.
        Command::Login(_) | Command::Context { .. } => Ok(()),
        Command::Logout => login::logout(client).await,
        Command::Whoami => login::whoami(who, client, output).await,
        Command::Status => status::run(client, output).await,
        Command::Password(password) => login::password(client, password).await,
        Command::Values(command) => values::run(command, client, output).await,
        Command::History(command) => history::run(command, client, output).await,
        Command::Events(command) => events::run(command, client, output).await,
        Command::Alarms(command) => alarms::run(command, client, output).await,
        Command::Notifications(command) => notifications::run(command, client, output).await,
        Command::Notifiers(command) => notifiers::run(command, client, output).await,
        Command::NotificationGroups(command) => {
            notification_groups::run(command, client, output).await
        }
        Command::Audit(command) => audit::run(command, client, output).await,
        Command::Namespace(command) => namespace::run(command, client, output).await,
        Command::Integrations(command) => integrations::run(command, client, output).await,
        Command::Gateways(command) => gateways::run(command, who, client, output).await,
        Command::Profiles(command) => profiles::run(command, client, output).await,
        Command::Views(command) => views::run(command, client, output).await,
        Command::Graphics(command) => graphics::run(command, client, output).await,
        Command::Tenant(command) => tenant::run(command, client, output).await,
        Command::Backups(command) => backups::run(command, client, output).await,
        Command::Users(command) => users::run(command, client, output).await,
        Command::Providers(command) => providers::run(command, client, output).await,
        Command::Screens(command) => screens::run(command, client, output).await,
        Command::Roles(command) => roles::run(command, client, output).await,
        Command::ServiceAccounts(command) => service_accounts::run(command, client, output).await,
        Command::Tokens(command) => tokens::run(command, client, output).await,
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_commands_are_well_defined() {
        Arguments::command().debug_assert();
    }
}
