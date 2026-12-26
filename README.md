# cokuyo

The command of [Cokuyo](https://github.com/Cokuyo), a SCADA platform. It works
with the variables of a server and administers it, from a terminal or a script.

```sh
cokuyo login https://planta-norte
cokuyo values watch /north/line1/temperature
cokuyo values write /north/pump1/start true
cokuyo history /north/pump1/speed --from 2026-12-01 --every 1h
cokuyo alarms list /north
cokuyo audit /north/pump1 --from 2026-12-01
cokuyo namespace apply line1.yaml
cokuyo users list --output json
```

It uses the public [Rust SDK](https://github.com/Cokuyo/cokuyo-rust) and nothing
else, so it can do what the account that logged in may do. Until version 1.0,
anything may change.

## Installing it

| System | How |
| --- | --- |
| macOS, and Linux with Homebrew | `brew install cokuyo/tap/cokuyo` |
| Debian, Ubuntu, Raspberry Pi OS | The package `cokuyo-cli`, from the repository of the server or as a `.deb` file |
| Red Hat, Rocky, Alma, Fedora | The package `cokuyo-cli`, from the repository of the server or as an `.rpm` file |
| Any other | An archive with the program, or `cargo install --locked --git https://github.com/Cokuyo/cokuyo-cli` with [Rust](https://rustup.rs) |

The packages and the archives are in the
[releases](https://github.com/Cokuyo/cokuyo-cli/releases). The server does not need it, and it does
not need the server in the same computer.

## Commands

`cokuyo <command> --help` explains each one.

| Command | What it does |
| --- | --- |
| `login`, `logout`, `whoami`, `password` | Log in to a server, log out, show who is logged in, change your password. |
| `context` | The servers where you logged in. `context use <name>` goes to another. |
| `status` | How the server is: its disk, its certificate, its log, its history, its integrations and its gateways. It needs to see all the variables. |
| `values` | `read`, `write` and `watch` variables. |
| `history` | Show what variables had in the past, or download it as CSV or Parquet. `history status` tells how the history is. |
| `events` | Search what happened: alarms, the server itself, and who did what. Or download it as CSV or Parquet. |
| `alarms` | `list` and `watch` those that need attention, `acknowledge`, `shelve` and `unshelve` them, take them `out-of-service` and `back-in-service`. |
| `notifications` | Who is told of the alarms and when: `list` the rules, `apply` a YAML file and `export` it, `enable`, `disable`, `rename` and `remove` them. |
| `notifiers` | What they are told through: `list` and `show` them, `test` one, `rename` and `remove` them. |
| `notification-groups` | `list`, `rename` and `remove` the groups of users who are told together. |
| `audit` | Only who did what: writes, changes of the configuration and logins. `audit verify` checks that nobody changed it. |
| `namespace` | `show` the tree, `find` variables, `rename`, `move` and `remove` folders and variables, `apply` a YAML file and `export` it. |
| `integrations` | `list` and `show` them, `apply` a YAML file and `export` it, `enable`, `disable`, `rename` and `remove` them, see the `plugins`, and give the token of an External driver. |
| `gateways` | The plant gateways: `add` one and get the command for its computer, `list` and `show` them, get a `new-code` to replace the computer, `update` them to the version of the server, `edit` and `remove` them. |
| `profiles` | `list` and `remove` the conversion profiles. |
| `views` | What the operators see of the plant: `list` the views, also only those `--using` a variable or a folder, `export` them as YAML and `apply` it, `rename` and `remove` them. `views entry` is the one that each role sees first. |
| `graphics` | The images and the symbols that the views show: `list` them, `add` files, `replace` the file of one, `download` it, `rename` and `remove` them, `export` them to a folder and `apply` it. |
| `tenant settings` | Show the settings, `set` them and `reset` them. |
| `tenant export`, `tenant import` | Take everything that a server has to another one, in a file with a password. |
| `backups` | `list` the backups that the server keeps, or `create` one now. |
| `providers` | `list`, `add`, `update` and `remove` the providers with whose accounts people log in, such as Google. |
| `screens` | `list`, `register`, `update` and `revoke` the control room screens, which operators take with their PIN. |
| `users`, `roles`, `service-accounts`, `tokens` | Who may log in, and what they may do. |

What removes something asks first. A script answers with `--yes`.

## The history

```sh
cokuyo history /north/pump1/speed --from 2026-12-01 --every 1d
cokuyo history /north/pump1/speed --from 2026-12-01 --file december.parquet
```

Without `--every`, it shows each value when there are few, and intervals when there are
many. A download has them all. The days are those of the plant, whose time zone is the
setting `general.time_zone`. A file has its name only once it is whole: until then it
ends in `.part`.

## Finding variables

```sh
cokuyo namespace find pump3 temperature
cokuyo namespace find --folder /north --state bad,empty --order time
```

Each word must be in the path of the variable: in its name, or in that of a folder it is in.

`cokuyo namespace apply line1.yaml --check` says what a file would create and change, without
doing it.

## The alarms

```sh
cokuyo alarms list /north --priority high
cokuyo alarms acknowledge 12@480 --comment "On my way"
cokuyo alarms shelve 12 --for 1h --reason "Cleaning the sensor"
```

`list` names each alarm as `12@480`: its id, and the batch where it became active. If the
alarm 12 became active again after that, acknowledging `12@480` is refused, because nobody
has seen the new one. With `12` alone, it is as it is now. Those that are shelved or out of
service are shown with `--hidden`.

The alarms of a variable are defined in the file of `namespace apply`.

## Who is told of the alarms

`cokuyo notifications apply told.yaml` creates what the file has and the tenant does not,
and changes the rest to be as it says. It removes nothing.

```yaml
notifiers:
  Plant mail:
    plugin: email
    settings: {server: mail.example.com, user: plant, from: plant@example.com}
    secrets: {password: the password}
groups:
  Night shift: [ana@example.com, luis@example.com]
rules:
  Ovens:
    alarms: {folders: [/north/ovens], variables: [/north/door]}
    min_priority: high
    tells_return: true
    steps:
      - {through: Plant mail, groups: [Night shift]}
      - {after: 10m, through: Plant mail, users: [boss@example.com]}
```

A step with `after` tells only of the alarms that are then still active and that nobody
acknowledged. With `alarms: all`, a rule is for every alarm. A user is told only of the
alarms of folders that they may see, while the `addresses` of a step, such as the URL of a
webhook, are told of all of them.

```sh
cokuyo integrations plugins email
cokuyo notifiers test "Plant mail" --to ana@example.com
```

The first one shows the settings of a plugin. `export` never writes the secrets.

## The views

The views are drawn in the web app. In a file they can go from one server to another, or be
kept with the rest of a project:

```sh
cokuyo views export Ovens --file ovens.yaml
cokuyo views apply ovens.yaml
cokuyo views entry set Ovens --role operator
```

```yaml
views:
  Ovens:
    size: [1920, 1080]
    elements:
      - id: 1
        type: tank
        at: [100, 80]
        size: [200, 300]
        variables: {level: /north/tank/level}
      - type: pipe
        from: {element: 1, at: [200, 150]}
        to: {at: [600, 230]}
```

The variables go by their paths, which must be in the server where the file is applied. The
elements go from back to front, and only those that a connector is joined to need an `id`.
`apply` removes no view, and the operators see each change at once. With `still: true`, nothing
moves in a view, such as a fan that turns.

## The images and the symbols

```sh
cokuyo graphics add hopper.svg photo.jpg
cokuyo graphics export plant-graphics
cokuyo graphics apply plant-graphics/graphics.yaml
```

They are SVG, PNG, JPEG or WebP, up to 5 MB each. A symbol is an SVG of up to 1 MB whose parts do
something with the values. The web app has an editor for that, and in a file it is so:

```yaml
graphics:
  Hopper:
    file: hopper.svg
    symbol:
      data:
        - {key: weight, name: Weight, kinds: [int, float]}
        - {key: running, name: Running, kinds: [bool]}
      actions:
        - {part: level, datum: weight, fill: {empty_at: 0, full_at: 500}}
        - {part: label, datum: weight, write: {decimals: 1}}
        - {part: motor, datum: running, color: {cases: [{is: true, color: full}]}}
```

A part has the name that somebody gave it in the drawing program. What it does is one of `color`,
`fill`, `turn`, `spin`, `move`, `show` and `write`. Apply the images and the symbols before the
views that show them, which name them with `graphic`.

## What happened

```sh
cokuyo events --category alarm --priority high --from 2026-12-01
cokuyo events /north --kind write --user ana@planta.com
cokuyo audit --from 2026-12-01 --file december.csv
cokuyo audit verify
```

The newest come first, 100 unless `--limit` says another number, and each account sees only
what it may read. The times are those of the plant.

`audit verify` checks that nobody changed or took out an entry, and ends with the code 4
when somebody did. It shows the last entry with its hash. Keep it somewhere outside the
server and give it back the next time with `--since`: then not even whoever can write on
the disk of the server can make up another trail.

## Integrations in a file

`cokuyo integrations apply plant.yaml` creates what the file has and the tenant does
not, and changes the rest to be as it says. It removes nothing, and one that is already
so goes on without a stop.

```yaml
profiles:
  Pressure 0-10 bar:
    - {plugin: linear-scale, settings: {raw_low: 4, raw_high: 20, low: 0, high: 10}}
integrations:
  Water:
    plugin: totalizer
    settings: {per: minute}
    points:
      - {variable: /north/flow, columns: {is: rate}}
      - {variable: /north/liters, columns: {is: total}}
  Oven:
    plugin: external
    points:
      - {variable: /north/oven/**, access: read-write}
      - {variable: /north/order, access: read}
```

`cokuyo integrations plugins <id>` shows the settings and columns of a plugin. An
`external` one is a program of your own that uses an SDK: `apply` gives its token once.
Secrets go in `secrets`, and `export` never writes them.

## At a plant that is far away

A plant gateway is a small computer at the plant, such as a Raspberry Pi, that runs
integrations there and connects out to the server.

```sh
cokuyo gateways add north --folder /north
```

It gives the command to use at that computer, with a code that works once and for an hour.
The integrations that name the gateway in `runs_on` run there, and may only write inside its
folder:

```yaml
integrations:
  Pump:
    plugin: raspberry-pi-pins
    runs_on: north
    points:
      - {variable: /north/pump/start, columns: {pin: 17, mode: output}}
```

Without `runs_on`, an integration stays where it is, and a new one runs in the server.
`runs_on: server` takes it back there. While the gateway is not connected it cannot be moved,
since it may still be at work.

Without a connection, the gateway goes on with its integrations and keeps on its disk what
they read. Everything reaches the history once the connection is back. `gateways edit` says how
much it may keep and what goes when that is full:

```sh
cokuyo gateways edit north --buffer-size 5GB --when-full drop-oldest
```

`gateways show` says how much is waiting.

`gateways list` says which gateways have an older version than the server. One can always be
updated at its computer, as any program there. The server can do it too, if the gateway allows
it:

```sh
cokuyo gateways edit north --remote-updates on
cokuyo gateways update north --file cokuyo-1.4.0-linux-arm64.release
```

The file is the release for the computer of the gateway, of the version of the server and signed
by Cokuyo. The server keeps it, so the next gateway with the same kind of computer needs no
`--file`. If the new version does not start, or does not stay connected, the gateway goes back
by itself to the one that it had, and the command says why. Its integrations start again, so
the outputs of its devices go to their safe value and wait there for the next write: choose the
moment.

When a computer breaks, `cokuyo gateways new-code north` lets another one take its place.

## Logging in

```sh
cokuyo login https://planta-norte
```

- **With the browser.** It opens the page of the server, where you log in as always, also with
  your second factor or with the account of a provider such as Google, and let the command in.
  The server asks every time, also when you were logged in already. Look at the computer and the
  time that the page shows, and allow only what you have just asked for.
- **Without a browser there**, as in a server that you reach by SSH or with `--no-browser`, it
  shows the address of the page. Open it on another computer or phone, and write in the terminal
  the code that it gives you.
- **With the password**, in the terminal: write your email where it asks for the code, or give it
  with `--email`. A script reads the password from the standard input with `--password-stdin`. It
  is never an option, which the other users of the machine would see.
- **Its session is its own.** It goes on when you log out in the browser, and ends with
  `cokuyo logout` or after 30 days without using it.
- **The session** is kept in the keychain of the operating system. Where there is
  none, or with `--no-keychain`, it is kept in a file that only you can read, and
  the login says so.
- **The server.** When its certificate is not trusted, the first login shows the
  fingerprint of its key and asks whether to trust it. Compare it with the one that
  `cokuyo-server init` showed. If the key changes later, the command refuses to
  connect.

The contexts are in `~/.config/cokuyo`, or `%APPDATA%\cokuyo` in Windows.
`COKUYO_CONFIG` gives another folder.

## In a script

A script logs in as a program, with the token of a service account, and keeps
nothing:

| Variable | What it has |
| --- | --- |
| `COKUYO_ADDRESS` | The server, such as `https://planta-norte`. |
| `COKUYO_TOKEN` | The token, from `cokuyo tokens create`. |
| `COKUYO_KEY` | The fingerprint of the key of the server, if its certificate is not trusted. |

`--output json` gives the result in the JSON of the REST API. `values watch` and
`alarms watch` give one JSON in each line. The result goes to the standard output, and everything else
to the standard error.

| Code | What it means |
| --- | --- |
| 0 | It is done. |
| 1 | It is not done, and the standard error says why. |
| 2 | The command is not well written. |
| 3 | A write, or what was asked of an alarm, had no answer, so it may be done or not. Look at how it is before doing it again. |
| 4 | A journal of events is not whole: somebody changed it, or it is damaged. |

## License

MIT; see [LICENSE](LICENSE).
