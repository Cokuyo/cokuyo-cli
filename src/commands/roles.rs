//! `roles`: what each account may do, and where.

use std::collections::BTreeMap;

use clap::{Args, Subcommand};
use cokuyo::api::role_ref::Role as Which;
use cokuyo::api::rule::Scope;
use cokuyo::api::{
    self, BuiltInRole, Everything, FolderAction, FolderList, ListRolesRequest, ListRolesResponse,
    Permissions, Role, RoleRef, Rule, TenantAction, folder_ref, variable_description,
};
use cokuyo::{Client, Error, ErrorCode};

use crate::ask;
use crate::commands::namespace::browse;
use crate::error::{Failure, Result};
use crate::output::{Output, table};

/// The roles that every tenant has, as the command names them.
const BUILT_IN: [(&str, BuiltInRole, &str); 5] = [
    ("viewer", BuiltInRole::Viewer, "views everything"),
    (
        "operator",
        BuiltInRole::Operator,
        "views, writes, and acknowledges and shelves alarms everywhere",
    ),
    (
        "engineer",
        BuiltInRole::Engineer,
        "what an operator does, and edits variables, alarms, integrations and views",
    ),
    (
        "tenant-administrator",
        BuiltInRole::TenantAdministrator,
        "everything in the tenant",
    ),
    (
        "auditor",
        BuiltInRole::Auditor,
        "reads the audit trail and nothing else",
    ),
];

const FOLDER_ACTIONS: [(&str, FolderAction); 7] = [
    ("view", FolderAction::View),
    ("write", FolderAction::Write),
    ("acknowledge", FolderAction::Acknowledge),
    ("shelve", FolderAction::Shelve),
    ("edit-variables", FolderAction::EditVariables),
    ("edit-alarms", FolderAction::EditAlarms),
    ("edit-integrations", FolderAction::EditIntegrations),
];

const TENANT_ACTIONS: [(&str, TenantAction); 5] = [
    ("views", TenantAction::Views),
    ("accounts", TenantAction::Accounts),
    ("gateways", TenantAction::Gateways),
    ("tenant", TenantAction::Tenant),
    ("audit", TenantAction::Audit),
];

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the roles: those that every tenant has, and those created here.
    List,
    /// Create a role.
    Create {
        /// Its name.
        name: String,
        #[command(flatten)]
        allowed: Allowed,
    },
    /// Change a role, and with it what every account that has it may do.
    Update {
        /// Its name or its id.
        role: String,
        /// Its new name.
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        allowed: Allowed,
    },
    /// Remove a role that no account has.
    Remove {
        /// Its name or its id.
        role: String,
        /// Do not ask.
        #[arg(short, long)]
        yes: bool,
    },
}

/// What a role allows. In a change, it is all that it allows from now on.
#[derive(Debug, Args)]
pub(crate) struct Allowed {
    /// Actions in a folder and everything inside it, such as view,write:/north.
    /// The folder / is everything. It may be given many times. The actions are
    /// view, write, acknowledge, shelve, edit-variables, edit-alarms and
    /// edit-integrations.
    #[arg(long, value_name = "ACTIONS:FOLDER", value_parser = read_rule)]
    allow: Vec<(Vec<FolderAction>, String)>,
    /// Actions on the tenant as a whole: views, accounts, gateways, tenant, audit.
    #[arg(long, value_name = "ACTIONS", value_delimiter = ',', value_parser = read_tenant_action)]
    allow_tenant: Vec<TenantAction>,
}

fn read_rule(text: &str) -> std::result::Result<(Vec<FolderAction>, String), String> {
    let (actions, folder) = text
        .split_once(':')
        .filter(|(_, folder)| folder.starts_with('/'))
        .ok_or("it has actions and a folder, such as view,write:/north")?;
    let actions = actions
        .split(',')
        .map(|name| find(&FOLDER_ACTIONS, name))
        .collect::<std::result::Result<_, _>>()?;
    Ok((actions, folder.to_owned()))
}

fn read_tenant_action(name: &str) -> std::result::Result<TenantAction, String> {
    find(&TENANT_ACTIONS, name)
}

fn find<T: Copy>(all: &[(&str, T)], name: &str) -> std::result::Result<T, String> {
    let found = all.iter().find(|(known, _)| *known == name.trim());
    found.map(|(_, action)| *action).ok_or_else(|| {
        let known: Vec<_> = all.iter().map(|(name, _)| *name).collect();
        format!("{name} is not one of {}", known.join(", "))
    })
}

pub(crate) async fn run(command: Command, client: &Client, output: &Output) -> Result<()> {
    match command {
        Command::List => list(client, output).await,
        Command::Create { name, allowed } => {
            let permissions = allowed.resolve(client).await?;
            let permissions = permissions.ok_or_else(|| {
                Failure::new("say what it allows, with --allow or --allow-tenant")
            })?;
            let request = api::CreateRoleRequest {
                name: name.clone(),
                permissions: Some(permissions),
            };
            let answer = client.api().create_role(request).await?;
            output.show(&answer, || format!("The role {name} is created."))
        }
        Command::Update {
            role,
            name,
            allowed,
        } => {
            let permissions = allowed.resolve(client).await?;
            if name.is_none() && permissions.is_none() {
                return Err(Failure::new("say what to change"));
            }
            let request = api::UpdateRoleRequest {
                id: custom(client, &role).await?.id,
                name,
                permissions,
                ..Default::default()
            };
            let answer = client.api().update_role(request).await?;
            output.show(&answer, || "Changed.".to_owned())
        }
        Command::Remove { role, yes } => {
            let role = custom(client, &role).await?;
            ask::before_removing(&format!("Remove the role {}?", role.name), yes)?;
            let request = api::DeleteRoleRequest { id: role.id };
            let answer = client.api().delete_role(request).await?;
            output.show(&answer, || format!("The role {} is removed.", role.name))
        }
    }
}

/// The roles that the tenant created.
pub(crate) async fn all(client: &Client) -> Result<ListRolesResponse> {
    let mut pages = client.api().pages(ListRolesRequest::default());
    let mut all = ListRolesResponse::default();
    while let Some(page) = pages.next().await? {
        all.roles.extend(page.roles);
    }
    Ok(all)
}

/// A role that the tenant created, by its name or its id.
async fn custom(client: &Client, name: &str) -> Result<Role> {
    let roles = all(client).await?.roles;
    if let Some(role) = with_name(&roles, name) {
        return Ok(role.clone());
    }
    Err(Failure::new(if built_in(name).is_some() {
        format!("{name} is of every tenant, and cannot be changed")
    } else {
        format!("there is no role {name}")
    }))
}

fn with_name<'a>(roles: &'a [Role], name: &str) -> Option<&'a Role> {
    let has_id = |role: &&Role| name.parse() == Ok(role.id);
    let named = roles.iter().find(|role| role.name == name);
    named.or_else(|| roles.iter().find(has_id))
}

fn built_in(name: &str) -> Option<BuiltInRole> {
    let found = BUILT_IN.iter().find(|(known, _, _)| *known == name);
    found.map(|(_, role, _)| *role)
}

/// The roles that a person names, which are built in or of the tenant.
pub(crate) async fn read(client: &Client, names: &[String]) -> Result<Vec<RoleRef>> {
    let is_every_built_in = names.iter().all(|name| built_in(name).is_some());
    let created = if is_every_built_in {
        Vec::new()
    } else {
        all(client).await?.roles
    };
    let roles = names.iter().map(|name| {
        let role = match built_in(name) {
            Some(role) => Which::BuiltIn(role.into()),
            None => {
                let role = with_name(&created, name);
                let role = role.ok_or_else(|| {
                    Failure::new(format_args!(
                        "there is no role {name}; see `cokuyo roles list`"
                    ))
                })?;
                Which::Custom(role.id)
            }
        };
        Ok(RoleRef { role: Some(role) })
    });
    roles.collect()
}

/// The names of some roles.
pub(crate) fn names(roles: &[RoleRef], created: &[Role]) -> String {
    let name = |role: &RoleRef| match role.role {
        Some(Which::BuiltIn(role)) => {
            let known = BUILT_IN
                .iter()
                .find(|(_, known, _)| i32::from(*known) == role);
            known.map_or_else(|| "?".to_owned(), |(name, _, _)| (*name).to_owned())
        }
        Some(Which::Custom(id)) => {
            let role = created.iter().find(|role| role.id == id);
            role.map_or_else(|| format!("role {id}"), |role| role.name.clone())
        }
        _ => "?".to_owned(),
    };
    roles.iter().map(name).collect::<Vec<_>>().join(", ")
}

async fn list(client: &Client, output: &Output) -> Result<()> {
    let answer = all(client).await?;
    let paths = if output.is_json() {
        BTreeMap::new()
    } else {
        let permissions = answer
            .roles
            .iter()
            .filter_map(|role| role.permissions.as_ref());
        folder_paths(client, permissions).await?
    };
    output.show(&answer, || {
        let built_in = BUILT_IN
            .iter()
            .map(|(name, _, what)| [String::new(), (*name).to_owned(), (*what).to_owned()]);
        let created = answer.roles.iter().map(|role| {
            let permissions = role.permissions.clone().unwrap_or_default();
            let what = describe(&permissions, &paths);
            [role.id.to_string(), role.name.clone(), what]
        });
        table(["ID", "ROLE", "MAY"], built_in.chain(created), "")
    })
}

/// The path of each folder that some permissions name by its id.
pub(crate) type FolderPaths = BTreeMap<u64, String>;

pub(crate) async fn folder_paths(
    client: &Client,
    permissions: impl IntoIterator<Item = &Permissions>,
) -> Result<FolderPaths> {
    let mut paths = FolderPaths::new();
    let rules = permissions.into_iter().flat_map(|all| &all.rules);
    let ids = rules.flat_map(|rule| match &rule.scope {
        Some(Scope::Folders(folders)) => folders.ids.as_slice(),
        _ => &[],
    });
    for id in ids {
        if !paths.contains_key(id)
            && let Some(path) = path_of(client, *id).await?
        {
            paths.insert(*id, path);
        }
    }
    Ok(paths)
}

/// The path of a folder. The server gives only those of variables, so it is that
/// of the first variable inside without its end. A folder with none has only its
/// id.
async fn path_of(client: &Client, folder: u64) -> Result<Option<String>> {
    const DEEPEST: usize = 64;
    let mut inside = folder;
    for depth in 1..DEEPEST {
        let found = match browse(client, folder_ref::Folder::Id(inside)).await {
            // It was removed, or the account may not view it.
            Err(Error::Server(error))
                if [ErrorCode::NotFound, ErrorCode::PermissionDenied].contains(&error.code) =>
            {
                return Ok(None);
            }
            found => found?,
        };
        if let Some(variable) = found.variables.first() {
            let request = api::DescribeVariablesRequest {
                ids: vec![variable.id],
                ..Default::default()
            };
            let answer = client.api().describe_variables(request).await?;
            let found = answer.variables.into_iter().next();
            let Some(variable_description::Result::Variable(found)) =
                found.and_then(|found| found.result)
            else {
                return Ok(None);
            };
            return Ok(without_end(&found.path, depth));
        }
        match found.folders.first() {
            Some(first) => inside = first.id,
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// A path without its last `count` names.
fn without_end(path: &str, count: usize) -> Option<String> {
    let mut path = path;
    for _ in 0..count {
        path = path.rsplit_once('/')?.0;
    }
    Some(if path.is_empty() { "/" } else { path }.to_owned())
}

/// What some permissions allow, in one line, as `--allow` takes it.
pub(crate) fn describe(permissions: &Permissions, paths: &FolderPaths) -> String {
    let mut folders: BTreeMap<String, Vec<i32>> = BTreeMap::new();
    for rule in &permissions.rules {
        let names = match &rule.scope {
            Some(Scope::Everything(_)) => vec!["/".to_owned()],
            Some(Scope::Folders(folders)) => {
                let name = |id: &u64| paths.get(id).cloned();
                let ids = folders.ids.iter();
                ids.map(|id| name(id).unwrap_or_else(|| format!("folder {id}")))
                    .collect()
            }
            _ => Vec::new(),
        };
        for name in names {
            folders.entry(name).or_default().extend(&rule.actions);
        }
    }
    let mut all = Vec::with_capacity(folders.len() + 1);
    for (folder, allowed) in folders {
        let actions = FOLDER_ACTIONS.iter();
        let actions = actions.filter(|(_, action)| allowed.contains(&(*action).into()));
        all.push(format!(
            "{}:{folder}",
            joined(actions.map(|(name, _)| *name))
        ));
    }
    if !permissions.tenant.is_empty() {
        let actions = TENANT_ACTIONS.iter();
        let actions = actions.filter(|(_, action)| permissions.tenant.contains(&(*action).into()));
        all.push(format!(
            "tenant: {}",
            joined(actions.map(|(name, _)| *name))
        ));
    }
    all.join("; ")
}

fn joined<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.collect::<Vec<_>>().join(",")
}

impl Allowed {
    /// `None` when nothing was said.
    async fn resolve(&self, client: &Client) -> Result<Option<Permissions>> {
        if self.allow.is_empty() && self.allow_tenant.is_empty() {
            return Ok(None);
        }
        let mut rules = Vec::with_capacity(self.allow.len());
        for (actions, folder) in &self.allow {
            let scope = match folder.trim_end_matches('/') {
                "" => Scope::Everything(Everything {}),
                folder => Scope::Folders(FolderList {
                    ids: vec![folder_id(client, folder).await?],
                    paths: Vec::new(),
                }),
            };
            rules.push(Rule {
                actions: actions.iter().map(|action| (*action).into()).collect(),
                scope: Some(scope),
            });
        }
        Ok(Some(Permissions {
            rules,
            tenant: self
                .allow_tenant
                .iter()
                .map(|action| (*action).into())
                .collect(),
        }))
    }
}

/// The id of a folder, which the folder it is in says.
async fn folder_id(client: &Client, path: &str) -> Result<u64> {
    let (parent, name) = path.rsplit_once('/').unwrap_or_default();
    let parent = if parent.is_empty() { "/" } else { parent };
    let found = browse(client, folder_ref::Folder::Path(parent.to_owned())).await?;
    let folder = found.folders.iter().find(|folder| folder.name == name);
    folder
        .map(|folder| folder.id)
        .ok_or_else(|| Failure::new(format_args!("{path}: there is no such folder")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_has_actions_and_a_folder() {
        let read = read_rule("view,write:/north/line1").expect("a rule");
        let actions = vec![FolderAction::View, FolderAction::Write];
        assert_eq!(read, (actions, "/north/line1".to_owned()));
        for text in ["view", "view:north", "fly:/north", ":/north"] {
            assert!(read_rule(text).is_err(), "{text}");
        }
    }

    #[test]
    fn permissions_are_shown_as_they_are_given() {
        let rule = |scope| Rule {
            actions: vec![FolderAction::View.into(), FolderAction::Write.into()],
            scope: Some(scope),
        };
        let permissions = Permissions {
            rules: vec![
                rule(Scope::Everything(Everything {})),
                Rule {
                    actions: vec![FolderAction::Shelve.into()],
                    scope: Some(Scope::Everything(Everything {})),
                },
                rule(Scope::Folders(FolderList {
                    ids: vec![4, 5],
                    paths: Vec::new(),
                })),
            ],
            tenant: vec![TenantAction::Audit.into()],
        };
        let paths = [(4, "/north".to_owned())].into();
        assert_eq!(
            describe(&permissions, &paths),
            "view,write,shelve:/; view,write:/north; view,write:folder 5; tenant: audit"
        );
    }

    #[test]
    fn the_path_of_a_folder_comes_from_a_variable() {
        assert_eq!(without_end("/a/b/c", 1).as_deref(), Some("/a/b"));
        assert_eq!(without_end("/a/b/c", 2).as_deref(), Some("/a"));
        assert_eq!(without_end("/a", 1).as_deref(), Some("/"));
        assert_eq!(without_end("/a", 3), None);
    }

    #[test]
    fn roles_are_found_by_name_and_then_by_id() {
        let role = |id, name: &str| Role {
            id,
            name: name.to_owned(),
            ..Default::default()
        };
        let roles = [role(1, "Night shift"), role(2, "1")];
        assert_eq!(
            with_name(&roles, "Night shift").map(|role| role.id),
            Some(1)
        );
        assert_eq!(with_name(&roles, "1").map(|role| role.id), Some(2));
        assert_eq!(with_name(&roles, "2").map(|role| role.id), Some(2));
        assert_eq!(with_name(&roles, "3").map(|role| role.id), None);
    }
}
