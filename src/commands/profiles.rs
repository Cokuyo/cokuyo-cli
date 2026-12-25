//! `profiles`: how the raw values of devices become those of variables.

use clap::Subcommand;
use cokuyo::Client;
use cokuyo::api::{
    ConversionProfile, DeleteProfileRequest, ListProfilesRequest, ListProfilesResponse,
};

use crate::ask;
use crate::commands::definitions::Scalar;
use crate::error::{Failure, Result};
use crate::output::{Output, table};

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the profiles.
    List,
    /// Remove a profile that no integration uses.
    Remove {
        /// Its name or its id.
        profile: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => {
            let answer = all(client).await?;
            output.show(&answer, || {
                let rows = answer.profiles.iter().map(|profile| {
                    [
                        profile.id.to_string(),
                        profile.name.clone(),
                        steps(profile),
                        profile.used_by.to_string(),
                    ]
                });
                let header = ["ID", "NAME", "STEPS", "USED BY"];
                table(header, rows, "There are no profiles.")
            })
        }
        Command::Remove { profile, yes } => {
            let all = all(client).await?.profiles;
            let has_id = |one: &&ConversionProfile| profile.parse() == Ok(one.id);
            let named = all.iter().find(|one| one.name == profile);
            let found = named.or_else(|| all.iter().find(has_id));
            let found =
                found.ok_or_else(|| Failure::new(format_args!("there is no profile {profile}")))?;
            ask::before_removing(&format!("Remove the profile {}?", found.name), yes)?;
            let request = DeleteProfileRequest {
                id: found.id,
                revision: Some(found.revision),
            };
            let answer = client.api().delete_profile(request).await?;
            output.show(&answer, || {
                format!("The profile {} is removed.", found.name)
            })
        }
    }
}

pub(crate) async fn all(client: &Client) -> Result<ListProfilesResponse> {
    let mut pages = client.api().pages(ListProfilesRequest::default());
    let mut all = ListProfilesResponse::default();
    while let Some(page) = pages.next().await? {
        all.profiles.extend(page.profiles);
    }
    Ok(all)
}

fn steps(profile: &ConversionProfile) -> String {
    if let Some(error) = &profile.error {
        return error.clone();
    }
    let steps = profile.steps.iter().map(|step| {
        let settings = Scalar::all_text(&step.settings);
        format!("{} {settings}", step.plugin).trim_end().to_owned()
    });
    steps.collect::<Vec<_>>().join("\n")
}
