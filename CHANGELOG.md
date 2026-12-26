# Changelog

## 0.7.0

- `login` opens the browser, where the person logs in as always, also with the account of a
  provider such as Google, and lets the command in. Where there is no browser, or with
  `--no-browser`, it shows the address of the page for another computer or phone, and asks for the
  code that it gives. `--email` logs in with the password in the terminal, as before. A server
  that is older than this asks for the email and the password too.
- `providers update --client-id`: the other id that a provider gave to the server. The linked
  accounts stay.
- `events` says with which provider somebody could not log in, and why.

## 0.6.0

- Packages for Debian and Red Hat, archives for Linux and macOS, and a formula of Homebrew.
- `users create --invite` and `users invite`: the user gets an email to choose how to log in, or
  you get the link to give them when the server sends no emails.
- `login` asks for the code of the second factor of whoever has one, or takes it with `--code`.
  `users remove-second-factor` is for whoever lost it.
- `providers`: `list`, `add`, `update` and `remove` the providers with whose accounts people can
  log in, such as Google or Microsoft.
- `screens`: `list`, `register`, `update` and `revoke` the control room screens, which stay on
  without anybody logged in, and which operators take with their PIN.
- `namespace find`: the variables with some words or in some state, such as those with a bad
  value, in the order that is asked for, with what they have.
- `namespace apply --check`: what a file would create and change, without doing it.
- `views`: `list`, `rename` and `remove` the views of the operators, and take them from one
  server to another in a YAML file with `export` and `apply`. `views list --using` says which
  ones use a variable or a folder, and `views entry` which one each role sees first.
- `backups`: `list` those that the server keeps, and `create` one now.
- `tenant export` takes everything that a server has away in one file with a password, and
  `tenant import` puts such a file in the place of what a server has.
- `graphics`: `list`, `add`, `replace`, `download`, `rename` and `remove` the images and the
  symbols that the views show, and take them from one server to another with `export` and
  `apply`. `views list --showing` says which views have one.

## 0.5.0

- `gateways`: the plant gateways, which run integrations at a plant that is far from the
  server. `add` gives the command with which the computer joins, and `new-code` another one,
  to replace it.
- `--buffer-size` and `--when-full` of `gateways add` and `edit`: how much a gateway keeps on
  disk while it has no connection, and what it throws away when that is full.
- `gateways update`: takes a gateway to the version of its server from anywhere, if it allows it
  with `--remote-updates` of `gateways add` and `edit`.
- `runs_on` in the file of `integrations apply`, with the gateway where an integration runs.

## 0.4.0

- `alarms`: `list` and `watch` those that need attention, `acknowledge` and `shelve` them, and
  take them `out-of-service` and `back-in-service`.
- `notifications`: which alarms are told, to whom and when, defined in a YAML file with `apply`
  and `export`. `notifiers`, which are also tried with `test`, and `notification-groups`.

## 0.3.0

- `events`: what happened in the plant, as a table, as JSON or as a CSV or Parquet file.
- `audit`: the same with only who did what, and `audit verify`, which checks that nobody
  changed it.

## 0.2.0

- `integrations`: they are defined in a YAML file with `apply` and `export`, shown, started,
  stopped and removed. An External driver gets its token, which can be replaced and revoked.
- `profiles`: the conversion profiles, which are defined in the same file.
- `history`: what variables had in the past, as a table, as JSON or as a CSV or Parquet
  file, and `history status`.

## 0.1.0

The first version, for the protocol 1.0 of Cokuyo:

- Logging in to several servers, as a person or as a program.
- Reading, writing and watching variables.
- The tree, the settings, users, roles, service accounts and tokens.
