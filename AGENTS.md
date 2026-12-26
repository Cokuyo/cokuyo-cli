# cokuyo-cli: instructions for agents

This repository holds the `cokuyo` command of Cokuyo. It is open source under the
MIT license.

## Layout

```
src/main.rs        the exit code, and Ctrl+C
src/commands/      one module for each group of commands; mod.rs lists them
                   definitions.rs is the YAML file of integrations and profiles
                   login/ is logging in: web.rs with a browser, way_back.rs where the browser
                   comes back to, trust.rs which servers are trusted
src/connect.rs     who asks: the person of a context, or a program with its token
src/contexts.rs    the file with the contexts
src/sessions.rs    the keychain, or a file, where the session of each one is
src/ask.rs         what is asked in the terminal
src/output.rs      tables and JSON
packaging/         the packages and the formula of Homebrew; package.sh makes them all
tests/commands.rs      the program against a simulated server
tests/real_server.rs   the program against a real one, only when it is asked for
```

## Rules

- The command only uses the Rust SDK, `cokuyo` on crates.io. What it needs of the
  server and the SDK does not have is added there first.
- It never touches the files of a server.
- The result goes to the standard output, and what is said to a person to the
  standard error. The JSON is that of the REST API.
- What removes something asks first, and takes `--yes`.
- The port where a browser comes back to is only of this computer, takes only the request that
  the command made, and sends the browser only to the server.
- A password or a token is never an option of a command.
- Names and values come from other people and devices: a table never shows their
  control characters as they are.
- The session changes only with its lock taken. Ctrl+C waits for it.
- No `unwrap`, `expect` or `panic!` outside tests, and no silent errors.
- Comments are few, for what is not obvious.
- Nothing here may depend on private Cokuyo code. Keep private details out of
  files, issues and pull requests: this repository is public.
- Write everything in English.

## Checking locally

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo deny check
packaging/package.sh <folder>        # on a Mac with Docker; it uploads nothing
COKUYO_SERVER=/path/to/cokuyo-server cargo test --locked --test real_server -- --ignored
```
