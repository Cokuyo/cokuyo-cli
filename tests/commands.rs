//! The commands against a simulated server, which answers what each test tells it.
#![expect(clippy::result_large_err, reason = "a test makes few of them")]

#[cfg(unix)]
#[path = "commands/browser.rs"]
mod browser;
mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Bytes, to_bytes};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use cokuyo::api;
use cokuyo::api::folder_ref::Folder as At;
use cokuyo::api::role_ref::Role as Which;
use common::{Person, Said};
use prost::Message;

const PASSWORD: &str = "grey pump by the river\n";

/// The messages of the login, which the SDK keeps for itself.
#[derive(Clone, PartialEq, Message)]
struct Session {
    #[prost(string, tag = "1")]
    access_token: String,
    #[prost(int64, tag = "2")]
    expires_us: i64,
    #[prost(string, tag = "3")]
    refresh_token: String,
}

#[derive(Clone, PartialEq, Message)]
struct WithSession {
    #[prost(message, optional, tag = "1")]
    session: Option<Session>,
}

#[derive(Clone, PartialEq, Message)]
struct Refresh {
    #[prost(string, tag = "1")]
    refresh_token: String,
}

/// The answer that the simulated server sends as a file.
const FILE: &[u8] = b"time,id\n1,7\n";

/// What was asked, as `POST /api/v1/users`, with its body.
type Asked = (String, Bytes);
type Answer = Result<Vec<u8>, (StatusCode, api::Error)>;

struct Server {
    address: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Server {
    /// `answer` is for everything but the login.
    async fn start(
        answer: impl Fn(&str, &Bytes) -> Answer + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::with(answer, |_, _| {
            Ok(session("refresh", Duration::from_secs(900)))
        })
        .await
    }

    /// One where `log_in` answers the login, and nothing else is asked.
    async fn guarded(
        log_in: impl Fn(&str, &Bytes) -> Answer + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::with(|what, _| not_asked(what), log_in).await
    }

    async fn with(
        answer: impl Fn(&str, &Bytes) -> Answer + Clone + Send + Sync + 'static,
        log_in: impl Fn(&str, &Bytes) -> Answer + Clone + Send + Sync + 'static,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
        let listener = listener.expect("a free port");
        let port = listener.local_addr().expect("an address").port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let all = Arc::clone(&asked);
        let app = Router::new().fallback(move |request: Request| async move {
            let what = format!("{} {}", request.method(), request.uri());
            let body = to_bytes(request.into_body(), usize::MAX).await;
            let body = body.expect("a body");
            all.lock()
                .expect("whole")
                .push((what.clone(), body.clone()));
            let done = match what.as_str() {
                "POST /api/v1/auth/login" | "POST /api/v1/auth/service-login" => {
                    log_in(&what, &body)
                }
                "GET /api/v1/auth/me" => Ok(me()),
                _ => answer(&what, &body),
            };
            let (status, body) = match done {
                Ok(body) => (StatusCode::OK, body),
                Err((status, error)) => (status, error.encode_to_vec()),
            };
            let kind = if body == FILE {
                "text/csv"
            } else {
                "application/x-protobuf"
            };
            (status, [(CONTENT_TYPE, kind)], body)
        });
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self {
            address: format!("http://localhost:{port}"),
            asked,
        }
    }

    /// The bodies of what was asked at an address.
    fn asked<T: Message + Default>(&self, what: &str) -> Vec<T> {
        let asked = self.asked.lock().expect("whole");
        let bodies = asked.iter().filter(|(asked, _)| asked == what);
        bodies
            .map(|(_, body)| T::decode(body.clone()).expect("the message"))
            .collect()
    }

    fn log_in(&self, name: &str) -> Person {
        let person = Person::new(name);
        let login = ["login", &self.address, "--email", "Ana@example.com"];
        let login = [&login[..], &["--password-stdin", "--no-keychain"]].concat();
        let said = person.run_with(&login, PASSWORD);
        said.says("Logged in to Planta Norte as Ana.");
        person
    }
}

/// A session with this refresh token.
fn session(refresh: &str, lasts: Duration) -> Vec<u8> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let end = now.expect("after 1970") + lasts;
    let session = Session {
        access_token: format!("access of {refresh}"),
        expires_us: i64::try_from(end.as_micros()).expect("not so late"),
        refresh_token: refresh.to_owned(),
    };
    let answer = WithSession {
        session: Some(session),
    };
    answer.encode_to_vec()
}

fn me() -> Vec<u8> {
    let account = api::GetCurrentAccountResponse {
        tenant_name: "Planta Norte".to_owned(),
        account: 1,
        name: "Ana".to_owned(),
        ..Default::default()
    };
    account.encode_to_vec()
}

fn refuse(status: StatusCode, code: api::ErrorCode, message: &str) -> Answer {
    let error = api::Error {
        code: code.into(),
        message: message.to_owned(),
        ..Default::default()
    };
    Err((status, error))
}

fn not_asked(what: &str) -> Answer {
    panic!("nobody should ask {what}")
}

fn user(id: u64, name: &str, role: Which) -> api::User {
    api::User {
        id,
        name: name.to_owned(),
        email: format!("{}@example.com", name.to_lowercase()),
        roles: vec![api::RoleRef { role: Some(role) }],
        active: id != 2,
        has_password: true,
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_logs_in_and_out() {
    let server = Server::start(|what, _| match what {
        "POST /api/v1/auth/logout" => Ok(Vec::new()),
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("whole");
    let host = server.address.trim_start_matches("http://");
    let name = host.replace(':', "-");
    let whoami = format!(
        "Name     Ana\nEmail    ana@example.com\nTenant   Planta Norte\n\
         Server   {}\nContext  {name}",
        server.address
    );
    person.run(&["whoami"]).gives(&whoami);
    let list = person.run(&["context", "--output", "json"]);
    list.says("\"current\": true");
    assert!(!list.out.contains("refresh"), "{list:?}");

    person.run(&["logout"]).says("Logged out.");
    let ended = "the session of ana@example.com at http://localhost";
    person.run(&["whoami"]).fails(ended);
    person.run(&["context", "remove", &name]).says("is removed");
    person.run(&["whoami"]).fails("nobody is logged in");
}

/// The message of the login, which the SDK keeps for itself.
#[derive(Clone, PartialEq, Message)]
struct LogIn {
    #[prost(string, tag = "4")]
    code: String,
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_with_a_second_factor_gives_its_code() {
    let server = Server::guarded(|_, body| {
        let given = LogIn::decode(body.clone()).expect("the message");
        if given.code == "123456" {
            return Ok(session("refresh", Duration::from_secs(900)));
        }
        let error = api::Error {
            code: api::ErrorCode::Unauthenticated.into(),
            message: "the second factor is missing".to_owned(),
            reason: api::ErrorReason::SecondFactorNeeded.into(),
            ..Default::default()
        };
        Err((StatusCode::UNAUTHORIZED, error))
    })
    .await;
    let person = Person::new("coded");
    let login = ["login", &server.address, "--email", "ana@example.com"];
    let login = [&login[..], &["--password-stdin", "--no-keychain"]].concat();
    person.run_with(&login, PASSWORD).fails("--code is missing");
    let login = [&login[..], &["--code", "123456"]].concat();
    person.run_with(&login, PASSWORD).says("Logged in to");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_gets_an_email_or_a_link() {
    const CREATE: &str = "POST /api/v1/users";
    let ana = || user(1, "Ana", Which::BuiltIn(4));
    let server = Server::start(move |what, _| match what {
        "GET /api/v1/users" => {
            let answer = api::ListUsersResponse {
                users: vec![ana()],
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        CREATE => {
            let invitation = api::Invitation {
                sent: true,
                ..Default::default()
            };
            let answer = api::CreateUserResponse {
                user: Some(ana()),
                invitation: Some(invitation),
            };
            Ok(answer.encode_to_vec())
        }
        "POST /api/v1/users/1/invitation" => {
            let invitation = api::Invitation {
                link: "https://plant/link#cky_1".to_owned(),
                problem: "no route to host".to_owned(),
                ..Default::default()
            };
            let answer = api::InviteUserResponse {
                invitation: Some(invitation),
            };
            Ok(answer.encode_to_vec())
        }
        "DELETE /api/v1/users/1/second-factor" => Ok(Vec::new()),
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("guest");
    let create = ["users", "create", "ana@example.com", "--name", "Ana"];
    let create = [&create[..], &["--role", "viewer", "--invite"]].concat();
    let sent = "An invitation was sent to ana@example.com. It works until ";
    person.run(&create).says(sent);
    let asked = server.asked::<api::CreateUserRequest>(CREATE);
    assert!(asked[0].password.is_empty());

    let again = person.run(&["users", "invite", "ana@example.com"]);
    assert!(
        again
            .out
            .starts_with("The email could not be sent: no route to host.")
    );
    assert!(
        again.out.ends_with("\nhttps://plant/link#cky_1\n"),
        "{again:?}"
    );
    let remove = ["users", "remove-second-factor", "1"];
    person.run(&remove).fails("add --yes");
    let remove = [&remove[..], &["--yes"]].concat();
    person
        .run(&remove)
        .gives("ana@example.com logs in with the password alone.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_is_managed_without_showing_its_secret() {
    const CREATE: &str = "POST /api/v1/providers";
    const UPDATE: &str = "PATCH /api/v1/providers/5";
    let server = Server::start(|what, _| match what {
        "GET /api/v1/providers" => {
            let provider = api::Provider {
                id: 5,
                name: "Google".to_owned(),
                issuer: "https://accounts.google.com".to_owned(),
                client_id: "plant".to_owned(),
                active: true,
                revision: 9,
            };
            let answer = api::ListProvidersResponse {
                providers: vec![provider],
                return_address: "https://plant/sign-on".to_owned(),
            };
            Ok(answer.encode_to_vec())
        }
        CREATE | UPDATE | "DELETE /api/v1/providers/5" => Ok(Vec::new()),
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("providers");
    person.run(&["providers", "list"]).gives(
        "ID  NAME    ADDRESS                      CLIENT ID  STATE\n\
         5   Google  https://accounts.google.com  plant      active\n\n\
         The address to register at each provider: https://plant/sign-on",
    );
    let issuer = ["--issuer", "https://accounts.google.com"];
    let add = [&["providers", "add", "Google"][..], &issuer].concat();
    let add = [&add[..], &["--client-id", "plant", "--secret-stdin"]].concat();
    let added = person.run_with(&add, "a secret\n");
    added.says("People can log in with Google");
    let asked = server.asked::<api::CreateProviderRequest>(CREATE);
    assert_eq!(asked[0].client_secret, "a secret");
    let off = ["providers", "update", "Google", "--active", "false"];
    person.run(&off).gives("Changed.");
    let other = ["providers", "update", "Google", "--client-id", "other"];
    person.run(&other).gives("Changed.");
    let asked = server.asked::<api::UpdateProviderRequest>(UPDATE);
    assert_eq!(asked[0].client_id, None);
    assert_eq!(asked[1].client_id.as_deref(), Some("other"));
    let remove = ["providers", "remove", "5", "--yes"];
    person.run(&remove).gives("The provider Google is removed.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_control_room_screen_is_registered_and_revoked() {
    const CREATE: &str = "POST /api/v1/screens";
    const UPDATE: &str = "PATCH /api/v1/screens/9";
    let server = Server::start(|what, _| match what {
        "GET /api/v1/screens" => {
            let viewer = api::RoleRef {
                role: Some(api::role_ref::Role::BuiltIn(
                    api::BuiltInRole::Viewer.into(),
                )),
            };
            let screen = |id, name: &str, idle_ms| api::Screen {
                id,
                name: name.to_owned(),
                roles: vec![viewer],
                idle_ms,
                revision: 4,
                ..Default::default()
            };
            let answer = api::ListScreensResponse {
                screens: vec![screen(9, "Pumps", None), screen(10, "Oven", Some(600_000))],
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        CREATE | UPDATE | "GET /api/v1/roles" | "DELETE /api/v1/screens/9" => Ok(Vec::new()),
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("screens");
    person.run(&["screens", "list"]).gives(
        "ID  NAME   ROLES   WITHOUT USE\n\
         9   Pumps  viewer  settings\n\
         10  Oven   viewer  10m",
    );
    let register = ["screens", "register", "K7QF-29XM", "--name", "Mill"];
    let register = [&register[..], &["--role", "viewer", "--idle", "5m"]].concat();
    person.run(&register).says("Mill is registered.");
    let asked = server.asked::<api::RegisterScreenRequest>(CREATE);
    assert_eq!(asked[0].code, "K7QF-29XM");
    assert_eq!(asked[0].idle_ms, Some(300_000));
    let update = ["screens", "update", "Pumps", "--idle", "settings"];
    person.run(&update).gives("Changed.");
    let asked = server.asked::<api::UpdateScreenRequest>(UPDATE);
    assert_eq!((asked[0].idle_ms, asked[0].revision), (Some(0), Some(4)));
    assert!(asked[0].roles.is_none());
    let revoke = ["screens", "revoke", "9", "--yes"];
    person.run(&revoke).gives("Pumps is revoked.");
}

/// Each refresh token works only once, and here no access token lasts, so every
/// command needs another.
#[tokio::test(flavor = "multi_thread")]
async fn commands_at_once_take_turns_with_the_session() {
    let next = Arc::new(Mutex::new("refresh".to_owned()));
    let server = Server::start(move |what, body| {
        assert_eq!(what, "POST /api/v1/auth/refresh");
        let asked = Refresh::decode(body.clone()).expect("the message");
        let mut next = next.lock().expect("whole");
        if asked.refresh_token != *next {
            let code = api::ErrorCode::Unauthenticated;
            return refuse(StatusCode::UNAUTHORIZED, code, "it was already used");
        }
        next.push('+');
        Ok(session(&next, Duration::ZERO))
    })
    .await;
    let person = server.log_in("turns");
    let file = std::fs::read_dir(&person.folder).expect("a folder");
    let file = file
        .map(|file| file.expect("read").path())
        .find(|path| path.extension().is_some_and(|end| end == "session"));
    let WithSession { session: kept } =
        WithSession::decode(session("refresh", Duration::ZERO).as_slice()).expect("a session");
    let kept = kept.expect("a session").encode_to_vec();
    std::fs::write(file.expect("the session"), kept).expect("written");

    let all: Vec<_> = (0..8)
        .map(|_| person.command(&["whoami"]).spawn().expect("started"))
        .collect();
    for command in all {
        let said = Said::from(command.wait_with_output().expect("ended"));
        said.says("Planta Norte");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_logs_in_with_its_token() {
    let server = Server::start(|what, _| not_asked(what)).await;
    let mut program = Person::new("program");
    program.variables = vec![("COKUYO_TOKEN", "cky_1".to_owned())];
    program.run(&["whoami"]).fails("COKUYO_ADDRESS");
    let address = server.address.clone();
    program.variables.push(("COKUYO_ADDRESS", address));
    program.run(&["whoami"]).says("Planta Norte");
    let other = program.run(&["whoami", "--context", "plant"]);
    other.fails("COKUYO_TOKEN is set");
    assert!(!program.folder.exists(), "it keeps nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_is_only_of_whoever_sees_the_server() {
    let server = Server::start(|what, _| match what {
        what if what.starts_with("GET /api/v1/namespace/find?") => {
            Ok(api::FindVariablesResponse::default().encode_to_vec())
        }
        what => not_asked(what),
    })
    .await;
    let person = server.log_in("health");
    person
        .run(&["status"])
        .fails("only whoever sees all the variables");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_has_every_page() {
    let server = Server::start(|what, _| match what {
        "GET /api/v1/users" => {
            let answer = api::ListUsersResponse {
                users: vec![user(1, "Ana", Which::BuiltIn(4))],
                next_cursor: "more".to_owned(),
            };
            Ok(answer.encode_to_vec())
        }
        "GET /api/v1/users?cursor=more" => {
            let answer = api::ListUsersResponse {
                users: vec![user(2, "Luis", Which::Custom(7))],
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        "GET /api/v1/roles" => {
            let role = api::Role {
                id: 7,
                name: "Night\u{1b}[2J".to_owned(),
                ..Default::default()
            };
            let answer = api::ListRolesResponse {
                roles: vec![role],
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("pages");
    person.run(&["users", "list"]).gives(
        "ID  NAME  EMAIL             ROLES                 STATE\n\
         1   Ana   ana@example.com   tenant-administrator  active\n\
         2   Luis  luis@example.com  Night\\u{1b}[2J        not active",
    );
    let json = person.run(&["users", "list", "-o", "json"]);
    let json: serde_json::Value = serde_json::from_str(&json.out).expect("JSON");
    assert_eq!(json["users"][1]["id"], "2");
    assert_eq!(
        json["users"][0]["roles"][0]["builtIn"],
        "BUILT_IN_ROLE_TENANT_ADMINISTRATOR"
    );
    assert!(json.get("nextCursor").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_is_confirmed() {
    const EDIT: &str = "POST /api/v1/namespace/edit";
    let server = Server::start(|what, _| match what {
        // The first is a variable, and the second is not.
        "GET /api/v1/namespace/variables?paths=%2Fnorth%2Fspeed&paths=%2Fnorth%2Fline1" => {
            let found = api::LocatedVariable::default();
            let found = api::variable_description::Result::Variable(found);
            let missing = api::variable_description::Result::Error(api::Error::default());
            let variables = [found, missing].map(|result| api::VariableDescription {
                result: Some(result),
            });
            let answer = api::DescribeVariablesResponse {
                variables: variables.into(),
            };
            Ok(answer.encode_to_vec())
        }
        EDIT => Ok(Vec::new()),
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("remove");
    let remove = ["namespace", "remove", "/north/speed", "/north/line1"];
    person.run(&remove).fails("add --yes");
    assert!(server.asked::<api::EditNamespaceRequest>(EDIT).is_empty());

    person
        .run(&[&remove[..], &["--yes"]].concat())
        .gives("Removed.");
    let asked = server.asked::<api::EditNamespaceRequest>(EDIT);
    let edits: Vec<_> = asked[0]
        .edits
        .iter()
        .map(|edit| edit.edit.clone())
        .collect();
    let folder = api::FolderRef {
        folder: Some(At::Path("/north/line1".to_owned())),
    };
    let variable = api::VariableRef {
        variable: Some(api::variable_ref::Variable::Path("/north/speed".to_owned())),
    };
    assert_eq!(
        edits,
        [
            Some(api::namespace_edit::Edit::RemoveVariable(variable)),
            Some(api::namespace_edit::Edit::RemoveFolder(folder)),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yaml_that_is_wrong_says_each_line() {
    let server = Server::start(|what, body| {
        assert_eq!(what, "POST /api/v1/namespace/import?folder=%2F");
        assert_eq!(body, "a: 1\nb: 2\n");
        let item = |line: u32| api::ItemError {
            position: line,
            error: Some(api::Error {
                message: format!("line {line}: it is wrong"),
                target: Some(api::error::Target::Field("yaml".to_owned())),
                ..Default::default()
            }),
        };
        let error = api::Error {
            code: api::ErrorCode::InvalidRequest.into(),
            items: vec![item(1), item(2)],
            ..Default::default()
        };
        Err((StatusCode::BAD_REQUEST, error))
    })
    .await;
    let person = server.log_in("yaml");
    let said = person.run_with(&["namespace", "apply", "-"], "a: 1\nb: 2\n");
    said.fails("2 things are wrong\n  line 1: it is wrong\n  line 2: it is wrong\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_token_is_the_only_result() {
    const CREATE: &str = "POST /api/v1/tokens";
    let server = Server::start(|what, _| match what {
        "GET /api/v1/service-accounts" => {
            let account = api::ServiceAccount {
                id: 5,
                name: "Recipes".to_owned(),
                ..Default::default()
            };
            let answer = api::ListServiceAccountsResponse {
                service_accounts: vec![account],
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        CREATE => {
            let answer = api::CreateServiceTokenResponse {
                secret: "cky_secret".to_owned(),
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("token");
    let create = ["tokens", "create", "Recipes"];
    person.run(&create).gives("cky_secret");
    person
        .run(&[&create[..], &["--expires-in", "90d"]].concat())
        .gives("cky_secret");
    let asked = server.asked::<api::CreateServiceTokenRequest>(CREATE);
    assert_eq!(asked[0].account, 5);
    assert!(asked[0].expires_us.is_none() && asked[1].expires_us.is_some());
    person
        .run(&["tokens", "create", "Other"])
        .fails("there is no service account Other");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_server_refuses_is_said() {
    let server = Server::start(|_, _| {
        let code = api::ErrorCode::PermissionDenied;
        refuse(StatusCode::FORBIDDEN, code, "the account has no permission")
    })
    .await;
    let person = server.log_in("refused");
    for command in [&["tenant", "settings"][..], &["roles", "list"]] {
        person.run(command).fails("the account has no permission");
    }
    let usage = person.run(&["values", "write", "/north/speed"]);
    assert_eq!(usage.code, Some(2), "{usage:?}");
}

fn float(value: f64) -> api::Data {
    api::Data {
        data: Some(api::data::Data::FloatValue(value)),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_is_shown_in_the_time_of_the_plant() {
    let server = Server::start(|what, _| {
        let (_, query) = what
            .split_once("/api/v1/history?")
            .expect("only the history");
        let mut series = api::HistorySeries {
            variable: 7,
            path: "/north/speed".to_owned(),
            ..Default::default()
        };
        if query.contains("HISTORY_READ_MODE_INTERVALS") {
            assert!(query.contains("interval=1d"), "{query}");
            series.intervals.push(api::HistoryInterval {
                start_us: 1_797_570_000_000_000,
                changes: 4,
                average: Some(2.0 / 3.0),
                max: Some(float(2.0)),
                last: Some(float(1.0)),
                last_quality: api::Quality::Bad.into(),
                last_reason: api::Reason::Stale.into(),
                ..Default::default()
            });
        } else {
            series.before = Some(api::Value {
                data: Some(float(0.5)),
                source_time_us: 1_797_570_000_000_000,
                quality: api::Quality::Good.into(),
                ..Default::default()
            });
        }
        let answer = api::ReadHistoryResponse {
            series: vec![series],
            gaps: vec![api::HistoryGap::default()],
            time_zone: "America/Bogota".to_owned(),
            ..Default::default()
        };
        Ok(answer.encode_to_vec())
    })
    .await;
    let person = server.log_in("history");
    let ask = ["history", "/north/speed", "--from", "2026-12-18"];
    let said = person.run(&ask);
    said.gives(
        "/north/speed\nTIME                     VALUE  QUALITY\n\
         2026-12-18 00:00:00.000  0.5    good",
    );
    said.says("The times are of America/Bogota.");
    said.says("could not keep the history from");
    person.run(&[&ask[..], &["--every", "1d"]].concat()).gives(
        "/north/speed\n\
         FROM                     AVERAGE  MIN  MAX  LAST  CHANGES  QUALITY\n\
         2026-12-18 00:00:00.000  0.667         2    1     4        bad: stale",
    );
    let json = person.run(&[&ask[..], &["-o", "json"]].concat());
    json.says("\"timeZone\": \"America/Bogota\"");
    assert!(!json.err.contains("The times"), "{json:?}");
    assert_eq!(person.run(&["history"]).code, Some(2));
    assert_eq!(person.run(&["history", "/north/speed"]).code, Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_has_its_name_only_when_it_is_whole() {
    let server = Server::start(|what, _| {
        let (_, query) = what
            .split_once("/api/v1/history/export?")
            .expect("only a download");
        if query.contains("%2Fnone") {
            return refuse(StatusCode::NOT_FOUND, api::ErrorCode::NotFound, "no such");
        }
        Ok(FILE.to_vec())
    })
    .await;
    let person = server.log_in("download");
    let ask = ["history", "/north/speed", "--from", "2026-12-18"];
    let text = str::from_utf8(FILE).expect("text");
    person
        .run(&[&ask[..], &["--format", "csv"]].concat())
        .gives(text);
    let file = person.folder.join("december.parquet");
    let name = file.to_str().expect("text");
    let said = person.run(&[&ask[..], &["--file", name]].concat());
    said.gives("");
    said.says("Written to");
    assert_eq!(std::fs::read(&file).expect("read"), FILE);
    let asked = server.asked.lock().expect("whole");
    let (last, _) = asked.last().expect("asked");
    assert!(last.contains("HISTORY_FORMAT_PARQUET"), "{last}");
    drop(asked);

    std::fs::remove_file(&file).expect("removed");
    let none = ["history", "/none", "--from", "2026-12-18", "--file", name];
    person.run(&none).fails("no such");
    let left = std::fs::read_dir(&person.folder).expect("a folder");
    let left = left.map(|file| file.expect("read").file_name());
    assert!(!left.into_iter().any(|name| {
        let name = name.to_string_lossy().into_owned();
        name.starts_with("december")
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_state_of_the_history_is_shown() {
    let server = Server::start(|what, _| {
        assert_eq!(what, "GET /api/v1/history/status");
        let status = api::GetHistoryStatusResponse {
            batches_behind: 3,
            bytes: 1_250_000,
            ..Default::default()
        };
        Ok(status.encode_to_vec())
    })
    .await;
    let person = server.log_in("status");
    person
        .run(&["history", "status"])
        .gives("Batches behind  3\nSize            1.2 MB");
}

fn write_of(number: u64) -> api::Event {
    api::Event {
        kind: "write".to_owned(),
        time_us: 1_797_570_000_000_000,
        author: Some(api::EventAuthor {
            kind: api::EventAuthorKind::User.into(),
            name: "Ana".to_owned(),
            ..Default::default()
        }),
        path: "/north/speed".to_owned(),
        before: "20.5".to_owned(),
        after: "21".to_owned(),
        times: 1,
        number,
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn who_did_what_is_shown() {
    const REFUSED: &str = r#"{"provider":{"id":4,"name":"Google"},"reason":"provider_not_linked"}"#;
    let server = Server::start(|what, _| {
        if what == "GET /api/v1/users" {
            let users = vec![user(4, "Ana", Which::Custom(1))];
            let users = api::ListUsersResponse {
                users,
                ..Default::default()
            };
            return Ok(users.encode_to_vec());
        }
        if what.starts_with("GET /api/v1/events/export?") {
            return Ok(FILE.to_vec());
        }
        let (_, query) = what.split_once("/api/v1/events?").expect("only the events");
        let is_second = query.contains("cursor=a");
        let refused = api::Event {
            kind: "login".to_owned(),
            refused: Some(api::ErrorCode::PermissionDenied.into()),
            times: 3,
            path: String::new(),
            details: REFUSED.to_owned(),
            after: String::new(),
            before: String::new(),
            ..write_of(1)
        };
        let answer = api::ReadEventsResponse {
            events: if is_second {
                vec![refused]
            } else {
                vec![write_of(2)]
            },
            next_cursor: if is_second { "" } else { "a" }.to_owned(),
            time_zone: "America/Bogota".to_owned(),
        };
        Ok(answer.encode_to_vec())
    })
    .await;
    let person = server.log_in("events");
    let said = person.run(&[
        "events",
        "/north",
        "--kind",
        "write",
        "--user",
        "ana@example.com",
    ]);
    said.gives(
        "TIME                     WHO  WHAT   ABOUT         DETAILS\n\
         2026-12-18 00:00:00.000  Ana  write  /north/speed  20.5 -> 21\n\
         2026-12-18 00:00:00.000  Ana  login                refused: permission denied, 3 times; \
         provider: Google; provider not linked",
    );
    said.says("The times are of America/Bogota.");
    let last = |of: &str| {
        let asked = server.asked.lock().expect("whole");
        let (last, _) = asked.last().expect("asked");
        assert!(last.contains(of), "{last}");
    };
    last("account=4");
    last("path=%2Fnorth");

    person
        .run(&["audit", "--user", "9", "--limit", "1"])
        .says("There may be more");
    last("account=9");
    last(
        "categories=EVENT_CATEGORY_ACTION&categories=EVENT_CATEGORY_CONFIGURATION&categories=EVENT_CATEGORY_ACCESS",
    );
    let alarms = ["events", "--category", "alarm", "--priority", "high"];
    let text = str::from_utf8(FILE).expect("text");
    person
        .run(&[&alarms[..], &["--format", "csv"]].concat())
        .gives(text);
    last("min_priority=ALARM_PRIORITY_HIGH");
    let json = person.run(&["events", "-o", "json"]);
    json.says("\"timeZone\": \"America/Bogota\"");
    assert_eq!(json.err, "");
    assert_eq!(person.run(&["events", "--limit", "0"]).code, Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_journal_that_was_changed_has_its_own_code() {
    let server = Server::start(|what, _| {
        let (_, query) = what
            .split_once("/api/v1/events/verification?")
            .expect("only the check");
        let is_changed = query.contains("OPERATION");
        let problem = api::EventChainProblem {
            kind: api::EventChainProblemKind::Changed.into(),
            first: 4,
            last: 4,
            message: "it was changed".to_owned(),
        };
        let answer = api::VerifyEventsResponse {
            after: "0_00".to_owned(),
            entries: 3,
            last: "3_ab".to_owned(),
            complete: !is_changed,
            problem: is_changed.then_some(problem),
            ..Default::default()
        };
        Ok(answer.encode_to_vec())
    })
    .await;
    let person = server.log_in("verify");
    let shown = "Entries checked  3\nLast good entry  3_ab";
    let said = person.run(&["audit", "verify", "--since", "1_cd"]);
    said.gives(shown);
    said.says("Nobody changed it.");
    said.says("no longer kept");
    let said = person.run(&["audit", "verify", "--journal", "operation"]);
    assert_eq!(said.code, Some(4), "{said:?}");
    assert_eq!(said.out.trim_end(), shown);
    assert!(said.err.contains("entry 4: it was changed"), "{said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_defines_an_external_driver() {
    const CREATE: &str = "POST /api/v1/integrations";
    let server = Server::start(|what, body| match what {
        "GET /api/v1/profiles" => Ok(api::ListProfilesResponse::default().encode_to_vec()),
        "GET /api/v1/integrations" => Ok(api::ListIntegrationsResponse::default().encode_to_vec()),
        CREATE => {
            let asked = api::CreateIntegrationRequest::decode(body.clone()).expect("the message");
            if asked.name == "Lathe" {
                let of_point = api::Error {
                    message: "it is already in the table".to_owned(),
                    target: Some(api::error::Target::Field("variable".to_owned())),
                    ..Default::default()
                };
                let item = api::ItemError {
                    position: 1,
                    error: Some(of_point),
                };
                let error = api::Error {
                    code: api::ErrorCode::InvalidRequest.into(),
                    items: vec![item],
                    ..Default::default()
                };
                return Err((StatusCode::BAD_REQUEST, error));
            }
            let answer = api::CreateIntegrationResponse {
                token: "cky_secret".to_owned(),
                ..Default::default()
            };
            Ok(answer.encode_to_vec())
        }
        _ => not_asked(what),
    })
    .await;
    let person = server.log_in("integrations");
    let apply = ["integrations", "apply", "-"];
    let yaml = "\
integrations:
  Oven:
    plugin: external
    points:
      - {variable: /oven/**, access: read-write}
";
    person
        .run_with(&apply, yaml)
        .gives("Oven is created. Its token, which is not shown again: cky_secret");
    let asked = server.asked::<api::CreateIntegrationRequest>(CREATE);
    assert_eq!(asked[0].plugin, "external");
    assert_eq!(asked[0].points[0].access(), api::PointAccess::ReadWrite);

    let repeated = "\
integrations:
  Lathe:
    plugin: external
    points: [{variable: /a, access: read}, {variable: /b, access: read}]
";
    person
        .run_with(&apply, repeated)
        .fails("Lathe: /b: variable: it is already in the table");
    let without = yaml.replace("access: read-write", "profile: Percent");
    person
        .run_with(&apply, &without)
        .fails("Oven: there is no profile Percent");
    person
        .run_with(&apply, "integrations:\n  Oven: {plugins: external}\n")
        .fails("plugins");
    let asked = server.asked::<api::CreateIntegrationRequest>(CREATE);
    assert_eq!(asked.len(), 2, "nothing else was asked");
}

/// The simulated gateway gets a third of the file each time that it is looked at, and the
/// version of the second update does not work.
#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_is_updated_with_a_file() {
    use api::GatewayUpdateState::{Done, Failed, Receiving, Starting};

    const PARTS: &str = "POST /api/v1/releases/linux-arm64/parts";
    const START: &str = "POST /api/v1/gateways/4/update";
    let release: Vec<u8> = (0..=u8::MAX).cycle().take(2_500_000).collect();
    let has_file = Arc::new(Mutex::new(false));
    let looks = Arc::new(Mutex::new(0));
    let size = release.len() as u64;
    let gateway = move |looks: usize| {
        let states = [Receiving, Receiving, Starting, Done, Receiving, Failed];
        let state = states[looks.min(states.len() - 1)];
        let update = api::GatewayUpdate {
            version: "1.2.3".to_owned(),
            state: state.into(),
            received: size / 3 * looks as u64,
            size,
            error: if state == Failed { "no light" } else { "" }.to_owned(),
            translations: Default::default(),
        };
        api::Gateway {
            id: 4,
            name: "north".to_owned(),
            remote_updates: true,
            status: Some(api::GatewayStatus {
                update: Some(update),
                ..Default::default()
            }),
            ..Default::default()
        }
    };
    let server = Server::start(move |what, _| {
        let release = |received| {
            Some(api::Release {
                computer: "linux-arm64".to_owned(),
                version: "1.2.3".to_owned(),
                size,
                received,
            })
        };
        let look = || {
            let mut looks = looks.lock().expect("whole");
            *looks += 1;
            Some(gateway(*looks - 1))
        };
        match what {
            "GET /api/v1/gateways" => {
                let gateways = vec![gateway(0)];
                let answer = api::ListGatewaysResponse {
                    gateways,
                    ..Default::default()
                };
                Ok(answer.encode_to_vec())
            }
            "POST /api/v1/releases" => {
                let had = std::mem::replace(&mut *has_file.lock().expect("whole"), true);
                let release = release(if had { size } else { 0 });
                Ok(api::CreateReleaseResponse { release }.encode_to_vec())
            }
            PARTS => Ok(api::AddReleasePartResponse::default().encode_to_vec()),
            START => {
                let gateway = look();
                Ok(api::StartGatewayUpdateResponse { gateway }.encode_to_vec())
            }
            "GET /api/v1/gateways/4" => {
                let gateway = look();
                Ok(api::GetGatewayResponse { gateway }.encode_to_vec())
            }
            _ => not_asked(what),
        }
    })
    .await;
    let person = server.log_in("updates");
    let file = person.folder.join("cokuyo.release");
    std::fs::write(&file, &release).expect("written");
    let update = ["gateways", "update", "north", "--file"];
    let update = [&update[..], &[file.to_str().expect("text")]].concat();

    let said = person.run(&update);
    said.gives("north works with the version 1.2.3.");
    said.says("The server takes the file of the version 1.2.3 for linux-arm64, 2.5 MB.");
    said.says("north has 30 % of it.");
    said.says("It starts the new version");
    let begun = server.asked::<api::CreateReleaseRequest>("POST /api/v1/releases");
    assert_eq!(begun[0].size, size);
    assert!(begun[0].end == release[release.len() - 4096..]);
    let parts = server.asked::<api::AddReleasePartRequest>(PARTS);
    let offsets: Vec<_> = parts.iter().map(|part| part.offset).collect();
    assert_eq!(offsets, [0, 1_000_000, 2_000_000]);
    let given: Vec<u8> = parts.into_iter().flat_map(|part| part.data).collect();
    assert!(given == release);

    // The server has the file already.
    person
        .run(&update)
        .fails("north goes on with the version that it had: no light");
    assert_eq!(server.asked::<api::AddReleasePartRequest>(PARTS).len(), 3);
    person
        .run(&["gateways", "update", "north", "--no-wait"])
        .says("north is being updated.");
}
