//! The commands against a real server, which is not in this repository. They run
//! only when they are asked for:
//!
//! ```sh
//! COKUYO_SERVER=/path/to/cokuyo-server cargo test --test real_server -- --ignored
//! ```

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::Person;

const PASSWORD: &str = "grey pump by the river\n";
const NEW: &str = "seven valves and a crane\n";
const SPEED: &str = "/north/pump1/speed";
const PATIENCE: Duration = Duration::from_secs(30);

/// A server with its own files and ports. It is killed when this is dropped.
struct Plant {
    folder: PathBuf,
    port: u16,
    management: u16,
    /// The fingerprint of its key, as `init` shows it.
    key: String,
    running: Option<Child>,
}

impl Plant {
    fn new(name: &str) -> Self {
        let name = format!("cokuyo-cli-plant-{}-{name}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).expect("a folder");
        // Both are taken at once, so that they are not the same.
        let ports = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").expect("a free port"));
        let [port, management] =
            ports.map(|listener| listener.local_addr().expect("an address").port());
        let mut plant = Self {
            folder,
            port,
            management,
            key: String::new(),
            running: None,
        };
        let mut init = plant.command();
        init.args([
            "init",
            "server",
            "--accept-eula",
            "--plant-name",
            "Planta Norte",
        ])
        .args([
            "--admin-email",
            "ana@example.com",
            "--admin-password-file",
            "-",
        ])
        .args(["--names", "plant.example", "--port", &port.to_string()])
        .arg("--data-folder")
        .arg(plant.folder.join("data"));
        let mut init = init
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("started");
        let mut stdin = init.stdin.take().expect("piped");
        stdin.write_all(PASSWORD.as_bytes()).expect("written");
        drop(stdin);
        let said = init.wait_with_output().expect("ended").stdout;
        let said = String::from_utf8(said).expect("text");
        let after = said.split("It must be this one:").nth(1).expect("the key");
        after
            .trim()
            .lines()
            .next()
            .expect("the key")
            .clone_into(&mut plant.key);
        plant.start();
        plant
    }

    fn command(&self) -> Command {
        let server = std::env::var_os("COKUYO_SERVER").expect("COKUYO_SERVER has the program");
        let mut command = Command::new(server);
        command
            .arg("--settings")
            .arg(self.folder.join("settings.yaml"))
            .env_remove("COKUYO_SERVER")
            .env(
                "COKUYO_TELEMETRY_MANAGEMENT_ADDRESS",
                format!("127.0.0.1:{}", self.management),
            );
        command
    }

    fn start(&mut self) {
        let mut run = self.command();
        run.arg("run").stdout(Stdio::null()).stderr(Stdio::null());
        self.running = Some(run.spawn().expect("started"));
        let since = Instant::now();
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(since.elapsed() < PATIENCE, "it was never open");
            sleep(Duration::from_millis(20));
        }
    }

    fn kill(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.kill();
            let _ = running.wait();
        }
    }

    fn address(&self) -> String {
        format!("https://localhost:{}", self.port)
    }
}

impl Drop for Plant {
    fn drop(&mut self) {
        self.kill();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn a_plant_is_worked_with_from_a_terminal() {
    let mut plant = Plant::new("terminal");
    let ana = Person::new("ana");
    let address = plant.address();
    let login = [
        "login",
        &address,
        "--email",
        "ana@example.com",
        "--name",
        "plant",
    ];
    let login = [&login[..], &["--password-stdin", "--no-keychain"]].concat();
    let login_of_ana = login.clone();
    ana.run_with(&login, PASSWORD).fails(&plant.key);
    let other = plant.key.replacen(&plant.key[..2], "00", 1);
    let with_key = |key| [&login[..], &["--key", key]].concat();
    ana.run_with(&with_key(&other), PASSWORD)
        .fails("has another key");
    ana.run_with(&with_key(&plant.key), PASSWORD)
        .says("Logged in to Planta Norte");
    // From now on it knows the key.
    ana.run_with(&login, PASSWORD)
        .says("Logged in to Planta Norte");

    let yaml = "\
north:
  pump[1:2]:
    speed: {type: float, unit: rpm, max: 3000}
  mode: {type: text, options: [auto, manual]}
  boxes: {type: int}
";
    let apply = ["namespace", "apply", "-"];
    let check = ["namespace", "apply", "-", "--check"];
    ana.run_with(&check, yaml).gives(
        "It would create or change 3 folders, create 4 variables and change 0. \
         Nothing is done yet.\n\
         create  /north/\n\
         create  /north/pump1/\n\
         create  /north/pump1/speed  float up to 3000\n\
         create  /north/pump2/\n\
         create  /north/pump2/speed  float up to 3000\n\
         create  /north/mode  text: auto, manual\n\
         create  /north/boxes  int",
    );
    ana.run_with(&apply, yaml)
        .gives("Created or changed 3 folders and 4 variables.");
    ana.run_with(&check, &yaml.replace("3000", "2500"))
        .says("create 0 variables and change 2.");
    ana.run(&["namespace", "find", "PUMP2", "speed"]).gives(
        "VARIABLE            VALUE  UNIT  QUALITY       TIME\n\
         /north/pump2/speed         rpm   no value yet",
    );
    let bad = [
        "namespace",
        "find",
        "--folder",
        "/north",
        "--state",
        "good,bad",
    ];
    ana.run(&bad).gives("There is no such variable.");
    ana.run_with(&apply, yaml)
        .gives("Nothing changed: the tree is already so.");
    ana.run(&["namespace", "show", "/north"]).gives(
        "NAME    TYPE                UNIT  DESCRIPTION\n\
         boxes   int\nmode    text: auto, manual\npump1/\npump2/",
    );
    ana.run(&["namespace", "show", SPEED])
        .says("float up to 3000");
    ana.run(&["namespace", "rename", "/north/pump2", "pump9"])
        .gives("Renamed.");
    ana.run(&["namespace", "move", "/north/pump9", "/"])
        .gives("Moved.");
    ana.run(&["namespace", "remove", "/pump9", "-y"])
        .gives("Removed.");
    ana.run(&["namespace", "show", "/pump9"])
        .fails("/pump9: there is no such folder");
    let exported = ana.run(&["namespace", "export"]);
    ana.run_with(&apply, &exported.out)
        .gives("Nothing changed: the tree is already so.");

    ana.run(&[
        "values",
        "write",
        SPEED,
        "1200",
        "/north/mode",
        "auto",
        "/north/boxes",
        "-5",
    ])
    .gives("3 values written.");
    let read = ana.run(&["values", "read", SPEED, "/north/boxes", "-o", "json"]);
    let read: serde_json::Value = serde_json::from_str(&read.out).expect("JSON");
    let data = |position: usize| &read["variables"][position]["current"]["value"]["data"];
    assert_eq!(data(0)["floatValue"], 1200.0);
    assert_eq!(data(1)["intValue"], "-5");
    let latest = ["--state", "good", "--order", "time", "--descending"];
    let found = ana.run(&[&["namespace", "find", "speed"], &latest[..]].concat());
    found.says("/north/pump1/speed  1200   rpm   good");
    let find = ["namespace", "find", "--folder", "/north", "--limit", "1"];
    let found = ana.run(&find);
    assert!(found.err.contains("These are 1 of 3."), "{found:?}");

    // The history follows a little later.
    let since = Instant::now();
    let today = ["history", SPEED, "--from", "2020-01-01"];
    while !ana.run(&today).out.contains("  1200  ") {
        assert!(since.elapsed() < PATIENCE, "it is not in the history");
        sleep(Duration::from_millis(100));
    }
    ana.run(&[&today[..], &["--every", "1y"]].concat())
        .says("AVERAGE");
    ana.run(&[&today[..], &["--format", "csv"]].concat())
        .says(",1200");
    let file = ana.folder.join("speed.parquet");
    let name = file.to_str().expect("text");
    ana.run(&[&today[..], &["--file", name]].concat())
        .says("Written to");
    let saved = std::fs::read(&file).expect("read");
    assert!(saved.starts_with(b"PAR1") && saved.ends_with(b"PAR1"));
    ana.run(&["history", "status"]).says("Every value since");

    let writes = ["audit", SPEED, "--kind", "write"];
    while !ana.run(&writes).out.contains(" -> 1200") {
        assert!(since.elapsed() < PATIENCE, "it is not in the audit trail");
        sleep(Duration::from_millis(100));
    }
    ana.run(&["events", "--kind", "tenant_started"])
        .says("tenant_started");
    ana.run(&["audit", "--format", "csv"]).says(",1200.0,");
    ana.run(&["audit", "verify"]).says("Nobody changed it.");

    ana.run(&["values", "write", SPEED, "9000"])
        .fails("outside the limits");
    ana.run(&["values", "write", "/north/mode", "fast"])
        .fails("/north/mode");

    let set = ["tenant", "settings", "set", "writes.per_second", "1000"];
    ana.run(&set).says("writes.per_second  1000");
    ana.run(&[
        "roles",
        "create",
        "pumps",
        "--allow",
        "view,write:/north/pump1",
    ])
    .says("is created");
    ana.run(&["roles", "list"]).says("view,write:/north/pump1");
    let create = ["users", "create", "luis@example.com", "--name", "Luis"];
    let create = [&create[..], &["--role", "pumps", "--password-stdin"]].concat();
    ana.run_with(&create, PASSWORD)
        .says("luis@example.com can log in");

    let luis = Person::new("luis");
    let login = [
        "login",
        &address,
        "--email",
        "luis@example.com",
        "--key",
        &plant.key,
    ];
    let login = [&login[..], &["--password-stdin", "--no-keychain"]].concat();
    luis.run_with(&login, &format!("{PASSWORD}{NEW}"))
        .says("as Luis");
    luis.run(&["whoami"]).says("view,write:/north/pump1");
    luis.run(&["values", "write", SPEED, "1300"])
        .gives("Written.");
    luis.run(&["values", "write", "/north/boxes", "1"])
        .fails("/north/boxes: there is no permission for it");
    ana.run(&["users", "deactivate", "luis@example.com"])
        .says("no longer");
    luis.run(&["whoami"]).fails("has ended; use `cokuyo login");

    ana.run(&[
        "service-accounts",
        "create",
        "Recipes",
        "--role",
        "operator",
    ])
    .says("Recipes is created");
    let token = ana.run(&["tokens", "create", "Recipes", "--expires-in", "1d"]);
    let mut program = Person::new("program");
    program.variables = vec![
        ("COKUYO_ADDRESS", address.clone()),
        ("COKUYO_TOKEN", token.out.trim().to_owned()),
        ("COKUYO_KEY", plant.key.clone()),
    ];
    program.run(&["whoami"]).says("Recipes");

    // What is watched goes on when the server comes back.
    let mut watch = program
        .command(&["values", "watch", "--every", SPEED])
        .spawn()
        .expect("started");
    let lines = BufReader::new(watch.stdout.take().expect("piped")).lines();
    let mut lines = lines.map(|line| line.expect("read"));
    let mut next = || lines.next().expect("it goes on");
    assert!(next().ends_with("speed  1300"));
    for speed in ["1301", "1302"] {
        ana.run(&["values", "write", SPEED, speed])
            .gives("Written.");
        assert!(next().ends_with(speed));
    }
    plant.kill();
    ana.run(&["values", "write", SPEED, "1"])
        .fails("there is no connection");
    plant.start();
    let since = Instant::now();
    while ana.run(&["values", "write", SPEED, "1303"]).code != Some(0) {
        assert!(since.elapsed() < PATIENCE, "it never came back");
        sleep(Duration::from_millis(100));
    }
    assert!(next().ends_with("1303"));
    watch.kill().expect("killed");
    watch.wait().expect("ended");

    let tokens = ana.run(&["tokens", "list", "Recipes", "-o", "json"]);
    let tokens: serde_json::Value = serde_json::from_str(&tokens.out).expect("JSON");
    let id = tokens["tokens"][0]["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    ana.run(&["tokens", "revoke", &id, "--yes"])
        .says("is revoked");
    program.run(&["whoami"]).fails("");

    // As if the server had another key since the first login.
    let contexts = ana.folder.join("contexts.json");
    let known = std::fs::read_to_string(&contexts).expect("read");
    std::fs::write(&contexts, known.replace(&plant.key, &other)).expect("written");
    ana.run(&["whoami"])
        .fails("has changed, and somebody may be");
    ana.run_with(&login_of_ana, PASSWORD)
        .fails("has changed, and somebody may be");
    std::fs::write(&contexts, known).expect("written");
    ana.run(&["logout"]).says("Logged out.");
    ana.run(&["context", "remove", "plant"]).says("is removed");
}

const HALL: &str = "\
profiles:
  Percent:
    - {plugin: linear-scale, settings: {raw_low: 0, raw_high: 100, low: 0, high: 1}}
integrations:
  Water:
    plugin: totalizer
    settings: {per: minute}
    points:
      - {variable: /hall/flow, columns: {is: rate}}
      - {variable: /hall/total, columns: {is: total}}
  Oven:
    plugin: external
    points:
      - {variable: /hall/oven/*, access: read-write}
      - {variable: /hall/flow, access: read}
";

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn integrations_are_defined_in_a_file() {
    let plant = Plant::new("integrations");
    let ana = Person::new("ana-integrations");
    let address = plant.address();
    let login = ["login", &address, "--email", "ana@example.com"];
    let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
    ana.run_with(&[&login[..], &more[..]].concat(), PASSWORD)
        .says("Logged in");
    let tree = "hall:\n  flow: {type: float}\n  oven:\n    heat: {type: float}\n";
    ana.run_with(&["namespace", "apply", "-"], tree)
        .says("Created");

    ana.run(&["integrations", "plugins"]).says("totalizer");
    ana.run(&["integrations", "plugins", "totalizer"])
        .says("second, minute, hour, day");
    let apply = ["integrations", "apply", "-"];
    let applied = ana.run_with(&apply, HALL);
    applied.says("The profile Percent is created.");
    applied.says("Water is created.");
    let token = applied.out.split("not shown again: ").nth(1);
    let token = token
        .unwrap_or_else(|| panic!("{applied:?}"))
        .lines()
        .next()
        .expect("a token");
    assert!(token.starts_with("cky_"), "{applied:?}");
    ana.run_with(&apply, HALL)
        .gives("The profile Percent is already so.\nOven is already so.\nWater is already so.");
    let exported = ana.run(&["integrations", "export"]);
    exported.says("access: read-write");
    ana.run_with(&apply, &exported.out)
        .gives("The profile Percent is already so.\nOven is already so.\nWater is already so.");
    let wrong = HALL
        .replace("Percent", "Other")
        .replace("is: total", "is: rate");
    let wrong = ana.run_with(&apply, &wrong);
    assert_eq!(wrong.code, Some(1), "{wrong:?}");
    let why = "/hall/total: columns.is: another point is a rate";
    assert!(wrong.err.contains(why), "{wrong:?}");
    ana.run(&["profiles", "remove", "Other", "--yes"])
        .gives("The profile Other is removed.");
    let changed = HALL.replace("per: minute", "per: hour");
    ana.run_with(&apply, &changed).says("Water is changed.");

    ana.run(&["integrations", "list"]).says("totalizer");
    let water = ana.run(&["integrations", "show", "Water"]);
    water.says("per hour");
    water.says("/hall/total  output");
    ana.run(&["integrations", "show", "Oven"])
        .says("/hall/oven/*  read and write");
    ana.run(&["integrations", "reset-memory", "Water", "-y"])
        .gives("Water starts again.");
    ana.run(&["integrations", "reset-memory", "Oven", "-y"])
        .fails("");

    ana.run(&["integrations", "create-token", "Oven"])
        .fails("add --yes");
    let another = ana.run(&["integrations", "create-token", "Oven", "--yes"]);
    assert!(another.out.starts_with("cky_"), "{another:?}");
    assert_ne!(another.out.trim(), token);
    ana.run(&["integrations", "revoke-token", "Oven", "--yes"])
        .gives("The token of Oven is revoked.");
    ana.run(&["integrations", "show", "Oven"])
        .says("Token   none");
    ana.run(&["integrations", "disable", "Oven"])
        .gives("It is disabled.");
    ana.run(&["integrations", "list"]).says("disabled");
    ana.run_with(&apply, &changed).says("Oven is already so.");
    ana.run(&["integrations", "enable", "Oven"])
        .gives("It is enabled.");
    ana.run(&["integrations", "rename", "Oven", "Furnace"])
        .gives("Renamed.");
    ana.run(&["integrations", "remove", "Furnace", "--yes"])
        .gives("The integration Furnace is removed.");
    ana.run(&["integrations", "show", "Furnace"])
        .fails("there is no integration Furnace");
}

/// The gateway joins with the very command that `add` gives.
#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn a_gateway_is_added_and_joins() {
    let plant = Plant::new("gateways");
    let ana = Person::new("ana-gateways");
    let address = plant.address();
    let login = ["login", &address, "--email", "ana@example.com"];
    let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
    ana.run_with(&[&login[..], &more[..]].concat(), PASSWORD)
        .says("Logged in");
    let status = ana.run(&["status"]);
    status.says("The server is good.");
    status.says("server/disk_free");
    status.says(" d\n");
    let add = ["gateways", "add", "north", "--folder", "/north"];
    ana.run(&add).fails("there is no such folder");
    ana.run_with(&["namespace", "apply", "-"], "north: {}\nsouth: {}\n")
        .says("Created");
    let added = ana.run(&add);
    added.says("The gateway north is added.");
    added.says("is only good on this machine");
    added.says(&plant.key);
    ana.run(&["gateways", "list"]).says("no computer yet");

    let pins = "\
integrations:
  Pump:
    plugin: raspberry-pi-pins
    runs_on: north
    points:
      - {variable: /north/pump, columns: {pin: 17, mode: output}}
";
    let apply = ["integrations", "apply", "-"];
    ana.run_with(&apply, &pins.replace("runs_on: north", "runs_on: west"))
        .fails("Pump: there is no gateway west");
    ana.run_with(&apply, &pins.replace("/north/pump", "/south/pump"))
        .fails("/south/pump");
    // Until its computer is there, nobody knows that it is not a Raspberry Pi.
    ana.run_with(&apply, pins).gives("Pump is created.");
    ana.run_with(&apply, pins).gives("Pump is already so.");
    ana.run_with(&apply, &pins.replace("    runs_on: north\n", ""))
        .gives("Pump is already so.");
    ana.run(&["integrations", "export"]).says("runs_on: north");
    ana.run(&["integrations", "list"]).says("north");
    ana.run(&["integrations", "show", "Pump"])
        .says("Runs on  north");
    ana.run(&["gateways", "remove", "north", "--yes"]).fails("");

    let computer = Computer::new();
    let join = added.out.split("cokuyo-server ").nth(1).expect("a command");
    computer.run(
        &format!("{join} --accept-eula"),
        "This machine is now the gateway north of Planta Norte.",
    );
    let since = Instant::now();
    let mut running = computer.command();
    let running = running
        .arg("run")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let running = Running(running.spawn().expect("started"));
    while !ana
        .run(&["gateways", "list"])
        .out
        .contains("connected since")
    {
        assert!(since.elapsed() < PATIENCE, "it never connected");
        sleep(Duration::from_millis(50));
    }
    ana.run(&["gateways", "show", "north"]).says("not there: ");
    ana.run(&["integrations", "list"])
        .says("not a Raspberry Pi");

    ana.run_with(&apply, &pins.replace("pin: 17", "pin: 18"))
        .fails("the plant gateway cannot use this plugin");
    ana.run(&["integrations", "remove", "Pump", "--yes"])
        .gives("The integration Pump is removed.");

    let edit = ["gateways", "edit", "north", "--buffer-size", "500MB"];
    ana.run(&edit).says("It is changed.");
    let shown = ana.run(&["gateways", "show", "north"]);
    shown.says("up to 500 MB; when it is full, it drops the oldest values");
    shown.says("only at its computer");
    let update = ["gateways", "update", "north"];
    ana.run(&update).fails("--remote-updates on");
    ana.run(&["gateways", "edit", "north", "--remote-updates", "on"])
        .gives("It is changed.");
    ana.run(&["gateways", "show", "north"])
        .says("from the server");
    ana.run(&update).fails("it is not older than the server");
    let wrong = [&update[..], &["--file", env!("CARGO_MANIFEST_PATH")]].concat();
    ana.run(&wrong)
        .fails("it is not a file of a release of Cokuyo");
    let edit = ["gateways", "edit", "north", "--name", "south"];
    ana.run(&[&edit[..], &["--folder", "/south"]].concat())
        .gives("It is changed.");
    ana.run(&["gateways", "new-code", "south"])
        .says("south has a new code.");
    ana.run(&["gateways", "remove", "south"]).fails("add --yes");
    ana.run(&["gateways", "remove", "south", "--yes"])
        .gives("The gateway south is removed.");
    ana.run(&["gateways", "list"])
        .says("There are no gateways.");
    drop(running);
}

/// The one of a gateway.
struct Computer(PathBuf);

impl Computer {
    fn new() -> Self {
        let name = format!("cokuyo-cli-gateway-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).expect("a folder");
        Self(folder)
    }

    fn command(&self) -> Command {
        let server = std::env::var_os("COKUYO_SERVER").expect("COKUYO_SERVER has the program");
        let mut command = Command::new(server);
        command
            .arg("--settings")
            .arg(self.0.join("settings.yaml"))
            .env_remove("COKUYO_SERVER")
            .env("COKUYO_STORAGE_DATA_FOLDER", self.0.join("data"))
            .env("COKUYO_TELEMETRY_MANAGEMENT_ADDRESS", "127.0.0.1:0");
        command
    }

    fn run(&self, arguments: &str, wanted: &str) {
        let data = self.0.join("data");
        let mut command = self.command();
        let command = command.args(arguments.split_whitespace());
        let said = command.arg("--data-folder").arg(data).output();
        let said = said.expect("ended");
        let all = String::from_utf8([said.stdout, said.stderr].concat()).expect("text");
        assert!(said.status.success() && all.contains(wanted), "{all}");
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const OVEN: &str = "\
oven:
  heat:
    type: float
    alarms:
      - {high: 100, priority: high, message: The oven is too hot}
  door:
    type: bool
    alarms:
      - {equals: true, priority: low, message: The door is open}
";

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn the_alarms_are_followed_and_acknowledged() {
    let mut plant = Plant::new("alarms");
    let ana = Person::new("ana-alarms");
    let address = plant.address();
    let login = ["login", &address, "--email", "ana@example.com"];
    let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
    ana.run_with(&[&login[..], &more[..]].concat(), PASSWORD)
        .says("Logged in");
    ana.run_with(&["namespace", "apply", "-"], OVEN)
        .says("Created");
    ana.run(&["alarms", "list"])
        .gives("No alarm needs attention.");

    let mut watch = ana
        .command(&["alarms", "watch", "/oven", "-o", "json"])
        .spawn()
        .expect("started");
    let lines = BufReader::new(watch.stdout.take().expect("piped")).lines();
    let mut lines = lines.map(|line| line.expect("read"));
    let mut next = || -> serde_json::Value {
        let line = lines.next().expect("it goes on");
        serde_json::from_str(&line).expect("JSON")
    };
    let first = next();
    assert_eq!(first["changed"], serde_json::json!([]), "{first}");
    let write = |variable: &str, value: &str| {
        ana.run(&["values", "write", variable, value])
            .gives("Written.");
    };
    write("/oven/heat", "120");
    let hot = next()["changed"][0].clone();
    assert_eq!(hot["message"], "The oven is too hot");
    assert_eq!(hot["priority"], "ALARM_PRIORITY_HIGH");
    let (id, seq) = (&hot["alarm"], &hot["activation"]["seq"]);
    let id = id.as_str().expect("an id");
    let old = format!("{id}@{}", seq.as_str().expect("a seq"));
    write("/oven/door", "true");
    assert_eq!(next()["changed"][0]["path"], "/oven/door");
    let list = ana.run(&["alarms", "list"]);
    list.says(&old);
    let place = |what: &str| list.out.find(what).expect(what);
    assert!(place("/oven/heat") < place("/oven/door"), "{list:?}");
    let high = ana.run(&["alarms", "list", "--priority", "medium"]);
    assert!(!high.out.contains("/oven/door"), "{high:?}");

    // It becomes active again, and nobody has seen this time.
    write("/oven/heat", "20");
    assert!(next()["changed"][0]["activation"]["returned"].is_object());
    write("/oven/heat", "130");
    let again = next()["changed"][0]["activation"]["seq"].clone();
    ana.run(&["alarms", "ack", &old]).fails("active again");
    let new = format!("{id}@{}", again.as_str().expect("a seq"));
    let acknowledge = ["alarms", "acknowledge", &new, "--comment", "On my way"];
    let done = format!("The alarm {id} is acknowledged.");
    ana.run(&acknowledge).gives(&done);
    let by = next()["changed"][0]["activation"]["acknowledged"].clone();
    assert_eq!(by["comment"], "On my way");
    ana.run(&["alarms", "ack", id]).says("already");
    ana.run(&["alarms", "list"]).says("acknowledged by");

    let shelve = ["alarms", "shelve", id, "--reason", "Cleaning", "--for"];
    ana.run(&[&shelve[..], &["9h"]].concat()).fails("8");
    ana.run(&[&shelve[..], &["1h"]].concat()).says("is shelved");
    assert_eq!(next()["removed"][0], id);
    let list = ana.run(&["alarms", "list"]);
    assert!(!list.out.contains("/oven/heat"), "{list:?}");
    ana.run(&["alarms", "list", "--hidden"]).says("Cleaning");

    // What is shelved and acknowledged is so after the server comes back.
    plant.kill();
    assert_eq!(next()["isCurrent"], false);
    plant.start();
    assert_eq!(next()["isCurrent"], true);
    ana.run(&["alarms", "unshelve", id])
        .says("no longer shelved");
    let back = next()["changed"][0].clone();
    assert_eq!(back["activation"]["acknowledged"]["comment"], "On my way");
    watch.kill().expect("killed");
    watch.wait().expect("ended");

    let off = ["alarms", "out-of-service", id, "--reason", "Repair"];
    ana.run(&off).says("is out of service");
    ana.run(&["alarms", "list", "--hidden"]).says("Repair");
    ana.run(&["alarms", "back-in-service", id])
        .says("is back in service");
    ana.run(&["alarms", "ack", "99999"]).fails("99999");
    ana.run(&["alarms", "unshelve", "99999"]).fails("99999");
}

/// A program that gets what a webhook sends, and gives each body.
fn receiver() -> (String, std::sync::mpsc::Receiver<serde_json::Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let address = format!("http://{}/alarms", listener.local_addr().expect("one"));
    let (give, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = BufReader::new(connection.expect("connected"));
            let mut length = 0;
            loop {
                let mut line = String::new();
                connection.read_line(&mut line).expect("a header");
                let line = line.trim().to_lowercase();
                if let Some(given) = line.strip_prefix("content-length:") {
                    length = given.trim().parse().expect("a length");
                }
                if line.is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            connection.read_exact(&mut body).expect("a body");
            let answer = b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
            connection.get_mut().write_all(answer).expect("answered");
            let body = serde_json::from_slice(&body).expect("JSON");
            if give.send(body).is_err() {
                return;
            }
        }
    });
    (address, got)
}

const TOLD: &str = "\
notifiers:
  Maintenance:
    plugin: webhook
    secrets: {secret: Bearer 1234}
groups:
  Night: [ana@example.com]
rules:
  Ovens:
    alarms: {folders: [/oven]}
    min_priority: medium
    tells_return: true
    steps:
      - {through: Maintenance, addresses: [ADDRESS]}
      - {after: 2s, through: Maintenance, addresses: [ADDRESS/late]}
";

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn the_alarms_are_told_as_a_file_says() {
    let mut plant = Plant::new("notifications");
    let ana = Person::new("ana-notifications");
    let address = plant.address();
    let login = ["login", &address, "--email", "ana@example.com"];
    let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
    ana.run_with(&[&login[..], &more[..]].concat(), PASSWORD)
        .says("Logged in");
    ana.run_with(&["namespace", "apply", "-"], OVEN)
        .says("Created");
    ana.run(&[
        "tenant",
        "settings",
        "set",
        "alarms.notification_window",
        "1s",
    ])
    .says("");
    ana.run(&["notifications", "list"]).says("nobody is told");
    ana.run(&["integrations", "plugins"]).says("notifier");
    ana.run(&["integrations", "plugins", "webhook"])
        .says("secret");

    let (url, told) = receiver();
    let next = || told.recv_timeout(PATIENCE).expect("it is told");
    let next_alarm = || {
        let body = next();
        assert_eq!(body["alarms"].as_array().map(Vec::len), Some(1), "{body}");
        body["alarms"][0].clone()
    };
    let file = TOLD.replace("ADDRESS", &url);
    let apply = ["notifications", "apply", "-"];
    let wrong = file
        .replace("groups: [Night]", "")
        .replace("/oven", "/other");
    let wrong = ana.run_with(&apply, &wrong);
    assert_eq!(wrong.code, Some(1), "{wrong:?}");
    assert!(wrong.err.contains("rule Ovens"), "{wrong:?}");
    ana.run_with(&apply, &file.replace("[ana@", "[nobody@"))
        .fails("Night: there is no user nobody@example.com");
    ana.run_with(&apply, &file)
        .says("The rule Ovens is created.");
    let exported = ana.run(&["notifications", "export"]);
    assert!(!exported.out.contains("1234"), "{exported:?}");
    ana.run_with(&apply, &exported.out).gives(
        "The notifier Maintenance is already so.\nThe group Night is already so.\n\
         The rule Ovens is already so.",
    );
    let list = ana.run(&["notifications", "list"]);
    list.says("/oven/**");
    list.says("after 2s, Maintenance: ");
    ana.run(&["notification-groups", "list"])
        .says("ana@example.com");

    let test = ["notifiers", "test", "Maintenance", "--to"];
    ana.run(&[&test[..], &[&url]].concat())
        .says("Check that it arrives");
    assert_eq!(next()["alarms"], serde_json::json!([]));
    ana.run(&[&test[..], &["http://127.0.0.1:1/"]].concat())
        .fails("could not send it");
    ana.run(&["notifiers", "show", "Maintenance"])
        .says("Secrets  secret");

    ana.run(&["values", "write", "/oven/door", "true"])
        .gives("Written.");
    ana.run(&["values", "write", "/oven/heat", "120"])
        .gives("Written.");
    let hot = next_alarm();
    assert_eq!(hot["message"], "The oven is too hot", "{hot}");
    assert_eq!(
        (&hot["event"], &hot["path"]),
        (&"active".into(), &"/oven/heat".into())
    );
    // The second step is told though the server was killed before it.
    plant.kill();
    plant.start();
    let mut late = next_alarm();
    if late["event"] == "active" {
        assert_eq!(late, hot, "only what it was about to store comes twice");
        late = next_alarm();
    }
    assert_eq!(late["event"], "unattended", "{late}");
    ana.run(&["values", "write", "/oven/heat", "20"])
        .gives("Written.");
    assert_eq!(next_alarm()["event"], "returned");
    assert_eq!(
        next_alarm()["event"],
        "returned",
        "the second step told it too"
    );
    ana.run(&["events", "--category", "alarm"])
        .says("notifier: Maintenance");

    ana.run(&["notifiers", "remove", "Maintenance", "--yes"])
        .fails("something else uses it");
    ana.run(&["namespace", "remove", "/oven", "--yes"])
        .fails("");
    ana.run(&["notifications", "disable", "Ovens"])
        .gives("It is disabled.");
    ana.run(&["notifications", "list"]).says("disabled");
    ana.run(&["notifications", "remove", "Ovens", "--yes"])
        .gives("The rule Ovens is removed.");
    ana.run(&["notification-groups", "remove", "Night", "--yes"])
        .gives("The group Night is removed.");
    ana.run(&["notifiers", "remove", "Maintenance", "--yes"])
        .gives("The notifier Maintenance is removed.");
}

const OVENS: &str = "\
views:
  Ovens:
    size: [800, 600]
    elements:
      - {id: 1, type: tank, at: [10, 20], size: [100, 200], variables: {level: /oven/heat}}
      - {type: pipe, from: {element: 1, at: [100, 50]}, to: {at: [400, 70]}}
      - {type: link, at: [500, 20], size: [90, 30], view: Plant}
  Plant:
    elements:
      - {type: link, at: [0, 0], size: [90, 30], view: Ovens, settings: {text: '12'}}
";

#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn the_views_go_from_one_server_to_another_in_a_file() {
    let plant = Plant::new("views");
    let ana = Person::new("ana-views");
    let address = plant.address();
    let login = ["login", &address, "--email", "ana@example.com"];
    let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
    ana.run_with(&[&login[..], &more[..]].concat(), PASSWORD)
        .says("Logged in");
    let apply = ["views", "apply", "-"];
    ana.run(&["views", "list"]).says("There are no views.");
    ana.run_with(&apply, OVENS).fails("\n  /oven/heat");
    ana.run_with(&["namespace", "apply", "-"], OVEN)
        .says("Created");
    ana.run_with(&apply, &OVENS.replace("view: Plant", "view: Other"))
        .fails("view Ovens: there is no view Other");
    ana.run_with(&apply, &OVENS.replace("element: 1", "element: 5"))
        .fails("view Ovens: element 2 (pipe)");
    ana.run(&["views", "list"]).says("There are no views.");

    ana.run_with(&apply, OVENS)
        .gives("The view Ovens is created.\nThe view Plant is created.");
    let exported = ana.run(&["views", "export"]);
    exported.says("level: /oven/heat");
    exported.says("view: Plant");
    let same = "The view Ovens is already so.\nThe view Plant is already so.";
    ana.run_with(&apply, &exported.out).gives(same);
    ana.run_with(&apply, OVENS).gives(same);
    let one = ana.run(&["views", "export", "Plant"]);
    assert!(!one.out.contains("tank"), "{one:?}");
    ana.run_with(
        &apply,
        &one.out.replace("'12'", "Go").replace("\"12\"", "Go"),
    )
    .gives("The view Plant is changed.");

    for path in ["/oven/heat", "/oven"] {
        let using = ana.run(&["views", "list", "--using", path]);
        using.says("800 x 600");
        assert!(!using.out.contains("1920"), "{using:?}");
    }
    ana.run(&["views", "list", "--using", "/oven/door"])
        .says("No view uses it.");
    ana.run(&["views", "list", "--leading-to", "Ovens"])
        .says("1920 x 1080");

    let folder = std::env::temp_dir().join(format!("cokuyo-graphics-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("created");
    let at = |file: &str| folder.join(file).display().to_string();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><script/>\
               <rect id='level'/></svg>";
    std::fs::write(at("Hopper.svg"), svg).expect("written");
    ana.run(&["graphics", "list"])
        .says("There are no images or symbols.");
    ana.run(&["graphics", "add", &at("Hopper.svg")])
        .gives("Hopper is added.");
    let yaml = "graphics: {Hopper: {file: Hopper.svg, symbol: {data: [{key: a, name: A, kinds: \
                [int]}], actions: [{part: level, datum: a, fill: {empty_at: 0, full_at: 9}}]}}}";
    std::fs::write(at("one.yaml"), yaml).expect("written");
    ana.run(&["graphics", "apply", &at("one.yaml")])
        .gives("Hopper is changed.");
    ana.run(&["graphics", "apply", &at("one.yaml")])
        .gives("Hopper is already so.");
    ana.run(&["graphics", "export", &at("all")]).says("");
    ana.run(&["graphics", "apply", &at("all/graphics.yaml")])
        .gives("Hopper is already so.");
    ana.run(&["graphics", "list"]).says("symbol");
    let showing = "views: {Yard: {elements: [{type: symbol, at: [0, 0], size: [9, 9], \
                   graphic: Hopper, variables: {a: /oven/heat}}]}}";
    ana.run_with(&apply, &showing.replace("Hopper", "Tower"))
        .fails("there is no image or symbol Tower");
    ana.run_with(&apply, showing)
        .gives("The view Yard is created.");
    ana.run(&["views", "export", "Yard"])
        .says("graphic: Hopper");
    ana.run(&["views", "list", "--showing", "Hopper"])
        .says("Yard");
    ana.run(&["graphics", "remove", "Hopper", "--yes"])
        .gives("Hopper is removed.");
    ana.run(&["views", "remove", "Yard", "--yes"])
        .gives("The view Yard is removed.");
    std::fs::remove_dir_all(&folder).expect("removed");

    ana.run(&["views", "entry", "set", "Ovens", "--role", "operator"])
        .gives("The first view is now Ovens.");
    ana.run(&["views", "entry", "set", "Plant"])
        .gives("The first view is now Plant.");
    let entry = ana.run(&["views", "entry"]);
    entry.says("operator              Ovens");
    entry.says("(everybody else)      Plant");
    ana.run(&["views", "entry", "clear", "--role", "operator"])
        .says("no first view");

    ana.run(&["views", "rename", "Ovens", "Hall"])
        .gives("Renamed.");
    ana.run(&["views", "remove", "Hall"]).fails("add --yes");
    ana.run(&["views", "remove", "Hall", "--yes"])
        .gives("The view Hall is removed.");
    ana.run(&["namespace", "remove", "/oven", "--yes"])
        .gives("Removed.");
    let since = Instant::now();
    let removed = ["audit", "--kind", "view_removed"];
    while !ana.run(&removed).out.contains("view Hall") {
        assert!(since.elapsed() < PATIENCE, "it is not in the audit trail");
        sleep(Duration::from_millis(100));
    }
}

/// Everything of a server goes to another, which had something else.
#[test]
#[ignore = "it needs a server, in COKUYO_SERVER"]
fn a_whole_tenant_goes_to_another_server() {
    const PROTECTED: &str = "a file for the other plant\n";
    let (north, south) = (Plant::new("tenant-north"), Plant::new("tenant-south"));
    let (ana, bea) = (Person::new("ana-tenant"), Person::new("bea-tenant"));
    let log_in = |person: &Person, plant: &Plant, password: &str| {
        let address = plant.address();
        let login = ["login", &address, "--email", "ana@example.com"];
        let more = ["--key", &plant.key, "--password-stdin", "--no-keychain"];
        person.run_with(&[&login[..], &more[..]].concat(), password)
    };
    log_in(&ana, &north, PASSWORD).says("Logged in");
    log_in(&bea, &south, PASSWORD).says("Logged in");
    ana.run_with(&["namespace", "apply", "-"], OVEN)
        .says("Created");
    ana.run_with(&["views", "apply", "-"], OVENS)
        .says("is created");
    ana.run(&["values", "write", "/oven/heat", "71.5"]).says("");
    let folder = std::env::temp_dir().join(format!("cokuyo-tenant-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("created");
    let file = folder.join("north.cokuyo").display().to_string();
    let with = ["--password-stdin"];
    let export = [&["tenant", "export", &file][..], &with].concat();
    ana.run_with(&export, "short\n").fails("12 characters");
    ana.run_with(&export, PROTECTED).says("Written to");

    bea.run_with(&["namespace", "apply", "-"], "south: {type: float}")
        .says("Created");
    bea.run(&["backups", "list"])
        .says("Nobody said that the key");
    bea.run(&["backups", "create"]).says("asked for");
    let import = [&["tenant", "import", &file][..], &with].concat();
    bea.run_with(&import, PROTECTED).fails("add --yes");
    let import = [&import[..], &["--yes"]].concat();
    bea.run_with(&import, "it is another password\n")
        .fails("password");
    let whole = std::fs::read(&file).expect("read");
    let cut = folder.join("cut.cokuyo").display().to_string();
    std::fs::write(&cut, &whole[..whole.len() - 1]).expect("written");
    let of_cut = ["tenant", "import", &cut, "--password-stdin", "--yes"];
    bea.run_with(&of_cut, PROTECTED).fails("not whole");
    bea.run(&["values", "read", "/south"]).says("/south");
    bea.run_with(&import, PROTECTED).says("What it had before");

    // It starts again by itself, with what the other one had.
    let since = Instant::now();
    loop {
        sleep(Duration::from_millis(200));
        let logged_in = log_in(&bea, &south, PASSWORD);
        if format!("{logged_in:?}").contains("Logged in")
            && bea
                .run(&["values", "read", "/oven/heat"])
                .out
                .contains("71.5")
        {
            break;
        }
        assert!(since.elapsed() < PATIENCE, "{logged_in:?}");
    }
    bea.run(&["views", "list"]).says("Ovens");
    let gone = bea.run(&["values", "read", "/south"]);
    assert!(gone.out.contains("no such variable"), "{gone:?}");
    bea.run(&["backups", "list"]).says("before an import");
    let audit = ["audit", "--kind", "tenant_imported"];
    loop {
        let trail = bea.run(&audit);
        if trail.out.contains("tenant_imported") {
            break;
        }
        assert!(
            since.elapsed() < PATIENCE,
            "{trail:?}, {:?}",
            bea.run(&["audit"])
        );
        sleep(Duration::from_millis(100));
    }
    std::fs::remove_dir_all(&folder).expect("removed");
}
