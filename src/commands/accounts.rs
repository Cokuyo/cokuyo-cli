//! What the commands of users and of service accounts share.

use cokuyo::Client;
use cokuyo::api::{ListUsersRequest, ListUsersResponse, RoleList, User};

use crate::commands::roles;
use crate::error::{Failure, Result};

pub(crate) async fn all_users(client: &Client) -> Result<ListUsersResponse> {
    let mut pages = client.api().pages(ListUsersRequest::default());
    let mut all = ListUsersResponse::default();
    while let Some(page) = pages.next().await? {
        all.users.extend(page.users);
    }
    Ok(all)
}

/// A user, by their email or their id.
pub(crate) async fn user(client: &Client, name: &str) -> Result<User> {
    let email = name.to_lowercase();
    let users = all_users(client).await?.users;
    let found = users
        .into_iter()
        .find(|user| user.email == email || name.parse() == Ok(user.id));
    found.ok_or_else(|| Failure::new(format_args!("there is no user {name}")))
}

/// The roles that an account has from now on, when some are given.
pub(crate) async fn new_roles(client: &Client, names: &[String]) -> Result<Option<RoleList>> {
    if names.is_empty() {
        return Ok(None);
    }
    let roles = roles::read(client, names).await?;
    Ok(Some(RoleList { roles }))
}

pub(crate) fn state(is_active: bool) -> String {
    if is_active { "active" } else { "not active" }.to_owned()
}
