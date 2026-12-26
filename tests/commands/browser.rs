//! Logging in with a browser, from a terminal.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

use super::*;

const REQUEST: &str = "7QK2-M4XD";
const CODE: &str = "K4T7-9QXM";
const START: &str = "POST /api/v1/auth/command";
const FINISH: &str = "POST /api/v1/auth/command/7QK2-M4XD/finish";

/// The messages, which the SDK keeps for itself.
#[derive(Clone, PartialEq, Message)]
struct Start {
    #[prost(uint32, optional, tag = "1")]
    port: Option<u32>,
}

#[derive(Clone, PartialEq, Message)]
struct Started {
    #[prost(string, tag = "1")]
    request: String,
    #[prost(string, tag = "2")]
    secret: String,
}

#[derive(Clone, PartialEq, Message)]
struct Finish {
    #[prost(string, tag = "1")]
    request: String,
    #[prost(string, tag = "2")]
    secret: String,
    #[prost(string, tag = "3")]
    code: String,
}

#[derive(Clone, PartialEq, Message)]
struct Finished {
    #[prost(message, optional, tag = "1")]
    session: Option<Session>,
    #[prost(string, tag = "2")]
    email: String,
}

/// A server whose page answers at once with what `returns` says, as the browser would.
async fn server(returns: &'static [&'static str]) -> Server {
    Server::start(move |what, body| match what {
        START => {
            let start = Start::decode(body.clone()).expect("the message");
            if let Some(port) = start.port {
                let port = u16::try_from(port).expect("a port");
                std::thread::spawn(move || {
                    for target in returns {
                        let mut browser = TcpStream::connect(("127.0.0.1", port)).expect("open");
                        let asks = format!("GET /{REQUEST}{target} HTTP/1.1\r\nHost: a\r\n\r\n");
                        browser.write_all(asks.as_bytes()).expect("sent");
                        let mut heard = String::new();
                        browser.read_to_string(&mut heard).expect("text");
                        assert!(heard.contains("/command/7QK2-M4XD\r\n"), "{heard}");
                    }
                });
            }
            let started = Started {
                request: REQUEST.to_owned(),
                secret: "cky_secret".to_owned(),
            };
            Ok(started.encode_to_vec())
        }
        FINISH => {
            let finish = Finish::decode(body.clone()).expect("the message");
            assert_eq!(finish.secret, "cky_secret");
            if finish.code != CODE {
                let error = api::Error {
                    code: api::ErrorCode::Unauthenticated.into(),
                    message: "it is not the code".to_owned(),
                    reason: api::ErrorReason::WrongCommandCode.into(),
                    ..Default::default()
                };
                return Err((StatusCode::UNAUTHORIZED, error));
            }
            let given = session("refresh", Duration::from_secs(900));
            let finished = Finished {
                session: WithSession::decode(&*given).expect("the message").session,
                email: "ana@example.com".to_owned(),
            };
            Ok(finished.encode_to_vec())
        }
        "POST /api/v1/auth/logout" => Ok(Vec::new()),
        _ => not_asked(what),
    })
    .await
}

/// Somebody whose browser opens nothing: the page of the server answers by itself.
fn person(name: &str) -> Person {
    let mut person = Person::new(name);
    person.variables.push(("BROWSER", "true".to_owned()));
    person
}

/// Runs a command in a terminal, where somebody types `input`. All that it says is
/// together.
fn in_terminal(person: &Person, arguments: &[&str], input: &str) -> Said {
    let mut command = Command::new("script");
    let program = person.command(arguments);
    let words = std::iter::once(program.get_program()).chain(program.get_args());
    let words: Vec<_> = words.map(|word| word.to_str().expect("text")).collect();
    if cfg!(target_os = "linux") {
        command.args(["-qec", &words.join(" "), "/dev/null"]);
    } else {
        command.args(["-q", "/dev/null"]).args(words);
    }
    for (name, value) in program.get_envs() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    for name in ["SSH_CONNECTION", "SSH_TTY"] {
        command.env_remove(name);
    }
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().expect("started");
    let mut stdin = child.stdin.take().expect("piped");
    stdin.write_all(input.as_bytes()).expect("typed");
    let output = child.wait_with_output().expect("ended");
    // Closing it before would end the terminal.
    drop(stdin);
    output.into()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_lets_the_command_in() {
    let server = server(&["?code=0000-0000", "?code=K4T7-9QXM"]).await;
    let person = person("browser");
    let login = ["login", &server.address, "--no-keychain"];
    let said = in_terminal(&person, &login, "");
    let page = format!("Opening {}/command/{REQUEST} in", server.address);
    said.says(&page);
    said.says("Allow it again in the browser.");
    said.says("Logged in to Planta Norte as Ana.");
    person.run(&["whoami"]).says("ana@example.com");

    // The name is of somebody else, so nobody uses the session that was given.
    let other = Server::start(|what, _| not_asked(what)).await;
    let taken = ["login", &other.address, "--email", "eva@example.com"];
    let taken = [
        &taken[..],
        &["--name", "taken", "--password-stdin", "--no-keychain"],
    ]
    .concat();
    person.run_with(&taken, PASSWORD).says("Logged in to");
    let again = [&login[..], &["--name", "taken"]].concat();
    let said = in_terminal(&person, &again, "");
    assert!(
        said.out.contains("the context taken is of eva@"),
        "{said:?}"
    );
    let ended = server.asked::<Start>("POST /api/v1/auth/logout");
    assert_eq!(ended.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_refuses_it_in_the_browser_ends_it() {
    let server = server(&[""]).await;
    let person = person("refused");
    let said = in_terminal(&person, &["login", &server.address, "--no-keychain"], "");
    assert!(said.out.contains("it was not allowed"), "{said:?}");
    assert!(server.asked::<Finish>(FINISH).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_browser_the_code_is_written() {
    let server = server(&[]).await;
    let person = person("written");
    let login = ["login", &server.address, "--no-keychain", "--no-browser"];
    let said = in_terminal(&person, &login, "0000-0000\nK4T7-9QXM\n");
    said.says(&format!("  {}/command/{REQUEST}\r\n", server.address));
    said.says("The page can give you another.");
    said.says("Logged in to Planta Norte as Ana.");
    assert_eq!(server.asked::<Start>(START), [Start { port: None }]);

    // Without a terminal nobody can be asked, so nothing is.
    person.run(&login).fails("--email is missing");
}
