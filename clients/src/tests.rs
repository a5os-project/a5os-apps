use super::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};

const USR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/usr");

/// A temporary account with the checkout's system files.
struct Account(Host);

impl Account {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("a5os-clients-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir(&home).unwrap();
        Self(Host {
            home,
            usr: PathBuf::from(USR),
            path: "/usr/bin:/bin".into(),
            timeout: Duration::from_secs(10),
        })
    }

    fn install(&self, path: &str) -> PathBuf {
        let path = self.0.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-client"),
            &path,
        )
        .unwrap();
        path
    }

    fn state(&self, path: &str, text: &str) {
        let path = self.0.home.join(".fake").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn log(&self) -> Vec<String> {
        let log = fs::read_to_string(self.0.home.join(".fake/log")).unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0.home);
    }
}

fn catalog() -> Catalog {
    let mut host = Host::current();
    host.usr = PathBuf::from(USR);
    Catalog::load(&host).unwrap()
}

const LINKS: [Link; 3] = [
    Link::Server("a5os-screen"),
    Link::Server("a5os-actions"),
    Link::Activity,
];

#[test]
fn a_newer_catalog_is_told_apart_from_a_damaged_one() {
    let parse = |text| Catalog::parse(text).err();
    assert_eq!(parse(r#"{"version": 2}"#), Some(CatalogError::Newer));
    for damaged in ["", "[]", r#"{"version": 0}"#, r#"{"version": 1}"#] {
        assert_eq!(parse(damaged), Some(CatalogError::Unreadable), "{damaged}");
    }
}

#[test]
fn every_placeholder_in_the_catalog_is_known() {
    let text = fs::read_to_string(Path::new(USR).join("share/a5os/agents/clients.json")).unwrap();
    let known = [
        "id",
        "server",
        "command",
        "plugins",
        "instructions",
        "schema",
        "schema_file",
        "output_file",
    ];
    for name in text
        .split('"')
        .filter_map(|word| word.strip_prefix('{')?.strip_suffix('}'))
    {
        assert!(known.contains(&name), "{name}");
    }
    for client in catalog().clients {
        let revoke = client.sandbox.unwrap().revoke.unwrap();
        assert!(revoke.page.starts_with("https://") && revoke.how.ends_with('.'));
        let hooks = client.hooks.unwrap();
        assert_eq!(hooks.add.len(), hooks.remove.len(), "{}", client.id);
    }
}

#[test]
fn plans_expand_to_single_arguments() {
    let catalog = catalog();
    let plan = |id, link| catalog.client(id).unwrap().plan(&catalog, link).unwrap();
    assert_eq!(
        plan("claude", Link::Server("a5os-actions")).add,
        [[
            "mcp",
            "add",
            "--scope",
            "user",
            "--transport",
            "stdio",
            "a5os-actions",
            "--",
            "/usr/bin/agent-actions",
            "--client",
            "claude"
        ]]
    );
    assert_eq!(
        plan("codex", Link::Server("a5os-screen")),
        Plan {
            add: vec![
                ["mcp", "add", "a5os-screen", "--", "/usr/bin/agent-mcp"]
                    .map(Into::into)
                    .into()
            ],
            remove: vec![["mcp", "remove", "a5os-screen"].map(Into::into).into()],
        }
    );
    assert_eq!(plan("codex", Link::Activity).add[0][3], PLUGINS);
    let claude = catalog.client("claude").unwrap();
    assert!(claude.plan(&catalog, Link::Server("unknown")).is_none());
}

#[test]
fn ask_keeps_text_literal_and_needs_a_sandbox() {
    let catalog = catalog();
    let request = |files| Request {
        instructions: "Plan {schema} $(id)",
        schema: "{}",
        files,
    };
    let claude = catalog.client("claude").unwrap();
    let command = claude.ask(&request(None)).unwrap();
    let after = |name: &str| {
        let at = command.args.iter().position(|arg| arg == name).unwrap();
        command.args[at + 1].as_str()
    };
    assert_eq!(after("--tools"), "");
    assert_eq!(after("--system-prompt"), "Plan {schema} $(id)");
    assert_eq!(after("--json-schema"), "{}");
    assert_eq!(command.preamble, "");
    assert_eq!(command.format, AskFormat::ClaudeStream);

    let codex = catalog.client("codex").unwrap();
    let files = RequestFiles {
        schema: "/run/schema.json",
        output: "/run/reply.json",
    };
    assert_eq!(codex.ask(&request(None)), Err(Unavailable::NeedsFiles));
    let command = codex.ask(&request(Some(files))).unwrap();
    assert_eq!(command.preamble, "Plan {schema} $(id)\n\n");
    assert!(command.args.contains(&"/run/schema.json".into()));
    assert!(!command.args.iter().any(|arg| arg.starts_with('{')));

    let (mut silent, mut open) = (claude.clone(), claude.clone());
    silent.ask = None;
    open.sandbox = None;
    for client in [silent, open] {
        assert!(!client.can_ask());
        assert_eq!(
            client.ask(&request(Some(files))),
            Err(Unavailable::Unsupported)
        );
    }
}

#[test]
fn the_sandbox_reports_its_own_sign_in() {
    let account = Account::new("sandbox");
    let catalog = catalog();
    let claude = catalog.client("claude").unwrap();
    let mut host = account.0.clone();
    host.usr = host.home.join("usr");
    host.timeout = Duration::from_millis(400);
    let helper = host.system(SANDBOX);
    fs::create_dir_all(helper.parent().unwrap()).unwrap();
    let says = |script: &str| {
        fs::write(&helper, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&helper, PermissionsExt::from_mode(0o700)).unwrap();
    };
    says("echo Ready");
    assert!(!host.has_sandbox(claude));
    assert_eq!(host.sandbox_sign_in(claude), None);
    let program = host.system("/usr/lib/a5os/agent-sandbox");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(program, "").unwrap();
    for (script, expected) in [
        (
            r#"[ "$*" = "login --status claude" ] && echo Ready"#,
            Ok(true),
        ),
        ("echo 'Sign in to use'", Ok(false)),
        ("echo Ready; exit 1", Err(Failure::Failed(1))),
        ("echo Ready or not", Err(Failure::Unreadable)),
        ("sleep 5", Err(Failure::NoResponse)),
    ] {
        says(script);
        assert_eq!(host.sandbox_sign_in(claude), Some(expected), "{script}");
    }
    // Removal counts only if the sign-in is gone afterwards.
    let state = host.home.join("signed-in");
    let logout = |command: &str| {
        fs::write(&state, "").unwrap();
        let state = state.display();
        says(&format!(
            r#"if [ "$*" = "logout claude" ]; then {command}; exit; fi
            [ "$*" = "login --status claude" ] || exit 9
            if [ -e '{state}' ]; then echo Ready; else echo 'Sign in to use'; fi"#
        ));
        host.sandbox_sign_out(claude)
    };
    let gone = format!("rm '{}'", state.display());
    assert_eq!(logout(&gone), Ok(()));
    assert_eq!(logout(&format!("{gone}; exit 1")), Ok(()));
    assert_eq!(logout("exit 1"), Err(Failure::Failed(1)));
    assert_eq!(logout("true"), Err(Failure::Failed(0)));
    let mut unknown = claude.clone();
    unknown.sandbox = None;
    assert!(host.sandbox_sign_out(&unknown).is_err());
    assert_eq!(host.sandbox_sign_in(&unknown), None);
}

#[test]
fn versions_compare_by_number() {
    let version = |text: &str| text.parse::<Version>();
    assert!(version("2.1.352").unwrap() > version("2.1.99").unwrap());
    assert_eq!(version("0.181.0-alpha.2").unwrap().to_string(), "0.181.0");
    for bad in ["", "2.1", "2.1.3.4", "v2.1.3", "latest"] {
        assert!(version(bad).is_err(), "{bad}");
    }
}

#[test]
#[ignore = "compares the A5OS dispatcher in a prepared desktop checkout"]
fn searches_in_the_order_of_a_workspace() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/a5os-desktop/usr/bin/a5os-agent");
    let account = Account::new("path");
    // Run only the dispatcher's own function, with its two variables.
    let output = std::process::Command::new("bash")
        .args([
            "-euc",
            r#"tools=$HOME/.local/share/a5os/agent-tools; usr=$2
               source <(sed -n '/^headless() {$/,/^}$/p' "$1"); headless; printf %s "$PATH""#,
            "test",
        ])
        .arg(script)
        .arg(&account.0.usr)
        .env("HOME", &account.0.home)
        .env("PATH", &account.0.path)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        account.0.search_path().into_string().unwrap()
    );
}

#[test]
fn classifies_who_manages_each_copy() {
    let account = Account::new("origin");
    let catalog = catalog();
    let claude = catalog.client("claude").unwrap();
    let find = || {
        account
            .0
            .find(claude)
            .map(|program| (program.path, program.origin))
    };
    assert_eq!(find(), None);
    let other = account.install(".bun/bin/claude");
    assert_eq!(find(), Some((other, Origin::Other)));
    let target = account.install(".local/share/claude/versions/2.1.352");
    let vendor = account.0.home.join(".local/bin/claude");
    fs::create_dir_all(vendor.parent().unwrap()).unwrap();
    // The real installer copies a file here. Resolve only the outer link.
    fs::remove_file(&target).unwrap();
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-client"),
        &target,
    )
    .unwrap();
    symlink(&target, &vendor).unwrap();
    assert_eq!(find(), Some((vendor, Origin::Vendor)));
    let managed = account.install(".local/share/a5os/agent-tools/bin/claude");
    assert_eq!(find(), Some((managed, Origin::Managed)));

    let mut system = account.0.clone();
    system.home = "/nonexistent".into();
    system.usr = account.0.home.join("usr");
    system.path = system.usr.join("bin").into();
    let packaged = account.install("usr/lib/claude");
    fs::remove_file(&packaged).unwrap();
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake-client"),
        &packaged,
    )
    .unwrap();
    fs::create_dir_all(system.usr.join("bin")).unwrap();
    symlink(&packaged, system.usr.join("bin/claude")).unwrap();
    assert_eq!(system.find(claude).unwrap().origin, Origin::Apt);
}

#[test]
fn both_clients_connect_and_disconnect() {
    let catalog = catalog();
    for id in ["claude", "codex"] {
        let account = Account::new(id);
        let host = &account.0;
        let client = catalog.client(id).unwrap();
        account.install(&format!(".local/bin/{id}"));
        let program = host.find(client).unwrap();
        assert_eq!(host.version(client, &program), Ok(client.minimum));
        assert_eq!(host.signed_in(client, &program), Ok(false));
        account.state(&format!("{id}/signed-in"), "");
        assert_eq!(host.signed_in(client, &program), Ok(true));
        let read = |link| host.connection(&catalog, client, &program, link);
        let set = |link, on| host.connect(&catalog, client, &program, link, on);
        for link in LINKS {
            assert_eq!(read(link), Ok(Connection::Off));
            assert_eq!(set(link, true), Ok(Connection::On));
        }
        assert!(LINKS.iter().all(|link| read(*link) == Ok(Connection::On)));
        // Turning on what is already on must not run another command.
        let before = account.log().len();
        assert_eq!(set(LINKS[0], true), Ok(Connection::On));
        assert_eq!(account.log().len(), before + 1);
        for link in LINKS {
            assert_eq!(set(link, false), Ok(Connection::Off));
        }
        assert!(
            !host
                .home
                .join(".fake")
                .join(id)
                .join("marketplace")
                .exists()
        );
    }
}

#[test]
fn entries_a_person_made_are_never_touched() {
    let catalog = catalog();
    let account = Account::new("conflict");
    let host = &account.0;
    account.install(".local/bin/claude");
    account.install(".local/bin/codex");
    let codex = |extra: &str| {
        format!(
            r#"{{"enabled": true, "transport": {{"type": "stdio", "command": "/usr/bin/agent-mcp", "args": []{extra}}}}}"#
        )
    };
    for (id, entry) in [
        ("claude", "  Type: stdio\n  Command: /opt/mine\n".into()),
        (
            "claude",
            "  Type: http\n  URL: http://127.0.0.1:9/mcp\n".into(),
        ),
        (
            "claude",
            "  Type: stdio\n  Command: /usr/bin/agent-mcp\n  Environment:\n    KEY=v\n".into(),
        ),
        ("codex", codex(r#", "env": {"KEY": "v"}"#)),
        ("codex", codex(r#", "cwd": "/tmp""#)),
        ("codex", codex("").replace("true", "false")),
    ] {
        let client = catalog.client(id).unwrap();
        let program = host.find(client).unwrap();
        account.state(&format!("{id}/servers/a5os-screen"), &entry);
        assert_eq!(
            host.connection(&catalog, client, &program, LINKS[0]),
            Ok(Connection::Changed),
            "{entry}"
        );
        for on in [true, false] {
            assert_eq!(
                host.connect(&catalog, client, &program, LINKS[0], on),
                Err(Failure::Conflict)
            );
        }
        let path = host.home.join(".fake").join(id).join("servers/a5os-screen");
        assert_eq!(fs::read_to_string(path).unwrap(), entry);
    }
    assert!(
        account
            .log()
            .iter()
            .all(|line| line.contains(" mcp get a5os-screen"))
    );
}

#[test]
fn failures_leave_nothing_behind() {
    let catalog = catalog();
    let account = Account::new("failure");
    let mut host = account.0.clone();
    host.timeout = Duration::from_millis(400);
    let client = catalog.client("claude").unwrap();
    account.install(".local/bin/claude");
    let program = host.find(client).unwrap();
    account.state("claude/fail-plugin", "");
    assert_eq!(
        host.connect(&catalog, client, &program, Link::Activity, true),
        Err(Failure::Failed(1))
    );
    // The first command had added the marketplace.
    assert!(
        account
            .log()
            .contains(&"claude plugin marketplace remove a5os".into())
    );
    assert!(!host.home.join(".fake/claude/marketplace").exists());

    account.state("claude/garbage", "");
    for link in LINKS {
        assert_eq!(
            host.connect(&catalog, client, &program, link, true),
            Err(Failure::Unreadable)
        );
    }
    account.state("claude/hang", "");
    assert_eq!(host.signed_in(client, &program), Err(Failure::NoResponse));
    fs::remove_file(&program.path).unwrap();
    assert_eq!(host.version(client, &program), Err(Failure::Failed(127)));
}

#[test]
fn commands_can_be_pasted() {
    let account = Account::new("shell");
    let steps = [vec!["mcp".into(), "it's $HOME".into(), String::new()]];
    assert_eq!(
        account
            .0
            .shell_text(&account.0.home.join(".local/bin/claude"), &steps),
        r"~/.local/bin/claude mcp 'it'\''s $HOME' ''"
    );
}
