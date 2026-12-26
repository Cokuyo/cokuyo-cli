//! `tenant export` and `tenant import`: taking everything that a tenant has from one
//! server to another.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use cokuyo::Client;
use cokuyo::api::{
    AddTenantImportPartRequest, Backup, FinishTenantImportRequest, StartTenantImportRequest,
    TenantExportInfo,
};

use crate::ask::{Passwords, is_somebody_there, is_sure};
use crate::commands::download::save;
use crate::error::{Failure, Result};
use crate::output::{Output, note, plain, time};

/// The size of each part of a file, in bytes.
const PART: u64 = 1_000_000;

pub(super) async fn export(client: &Client, file: &Path, password_stdin: bool) -> Result<()> {
    let mut passwords = Passwords::new(password_stdin)?;
    let password = passwords.new_one("A password for the file, of 12 characters or more")?;
    save(client.api().export_tenant(password).await?, file).await?;
    note("Nobody can open it without its password.");
    Ok(())
}

pub(super) async fn import(
    client: &Client,
    output: &Output,
    file: &Path,
    password_stdin: bool,
    is_yes_given: bool,
) -> Result<()> {
    if !is_yes_given && !is_somebody_there() {
        return Err(Failure::new("nobody is here to confirm it; add --yes"));
    }
    let password = Passwords::new(password_stdin)?.current("The password of the file")?;
    let (id, whole) = give(client, file, password).await?;
    let made = time(whole.made_us);
    note(format_args!(
        "The file has the server {} as it was on {made}.",
        plain(&whole.server)
    ));
    let question = "It takes the place of everything that this server has: its variables, history, \
                    views, integrations, users and gateways. Go on?";
    if !is_yes_given && !is_sure(question)? {
        return Err(Failure::new("nothing was changed"));
    }
    note("The server makes a backup of what it has first.");
    let before = finish(client, id).await?;
    output.line(&before, || {
        format!("Done. What it had before is in its backup {}.", before.name)
    })?;
    note(
        "The server starts again now. Log in again, with an account that the file has: `cokuyo \
         login`.",
    );
    Ok(())
}

/// Gives the server the whole file, which changes nothing yet.
async fn give(
    client: &Client,
    path: &Path,
    password: String,
) -> Result<(String, TenantExportInfo)> {
    let wrong = |error| Failure::new(format_args!("{}: {error}", path.display()));
    let mut file = File::open(path).map_err(wrong)?;
    let size = file.metadata().map_err(wrong)?.len();
    let request = StartTenantImportRequest { password };
    let begun = client.api().start_tenant_import(request).await?;
    let id = begun.import.unwrap_or_default().id;
    let (mut offset, mut tenths) = (0_u64, 0);
    loop {
        let mut data = Vec::new();
        let part = (&mut file).take(PART);
        { part }.read_to_end(&mut data).map_err(wrong)?;
        if data.is_empty() {
            return Err(Failure::new(format_args!(
                "{}: it is not whole",
                path.display()
            )));
        }
        let taken = data.len() as u64;
        let part = AddTenantImportPartRequest {
            id: id.clone(),
            offset,
            data,
        };
        let added = client.api().add_tenant_import_part(part).await?;
        if let Some(whole) = added.import.unwrap_or_default().whole {
            return Ok((id, whole));
        }
        offset += taken;
        let now = offset.saturating_mul(10) / size.max(1);
        if now > tenths {
            tenths = now;
            note(format_args!("The server has {} % of it.", now * 10));
        }
    }
}

async fn finish(client: &Client, id: String) -> Result<Backup> {
    loop {
        let request = FinishTenantImportRequest { id: id.clone() };
        let answer = client.api().finish_tenant_import(request).await?;
        if let Some(before) = answer.before {
            return Ok(before);
        }
    }
}
