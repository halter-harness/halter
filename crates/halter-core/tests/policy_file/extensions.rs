//! Reads the tables that set up servers, hooks, the web search, notes and helpers.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use halter_core::extensions::{HookTime, SearchService};
use halter_core::policy::{
    AdvisorSettings, ExtensionSettings, HookSettings, LocalServer, NoteSettings, SearchSettings,
    ServerPlace, ServerSettings, ServerWorkspace, offered_tool_name,
};
use halter_core::tool_word::ToolWord;

use super::*;

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// What stops the session for this user file: the key and what is wrong with it.
fn bad_value(text: &str) -> (String, String) {
    let scratch = Scratch::new();
    scratch.write_user(text);
    match scratch.read() {
        Err(PolicyError::BadValue { key, problem, .. }) => (key, problem),
        other => panic!("{text}\ngave {other:?}"),
    }
}

/// The hooks of the file in `every_key_of_the_tables_is_read`, the first of which starts `guard`.
fn the_two_hooks(guard: String) -> Vec<HookSettings> {
    vec![
        HookSettings {
            when: HookTime::BeforeCall,
            tools: words(&["shell", "github__create_issue"]),
            command: vec![guard, "--strict".to_owned()],
            read: Vec::new(),
            time_limit: Duration::from_secs(3600),
            enabled: true,
        },
        HookSettings {
            when: HookTime::AfterCall,
            tools: words(&["edit", "show"]),
            command: words(&["/opt/hooks/format.sh"]),
            read: vec![PathBuf::from("/opt/formatter")],
            time_limit: Duration::from_secs(10),
            enabled: false,
        },
    ]
}

#[test]
fn a_managed_github_connection_pins_the_official_endpoint_and_not_an_environment_key() {
    use halter_core::policy::{GITHUB_MCP_URL, server_table};
    use serde_json::json;

    let scratch = Scratch::new();
    let id = "0123456789abcdef0123456789abcdef";
    let place = ServerPlace::GitHub {
        connection: id.to_owned(),
    };
    scratch.write_user(&server_table("github", &place));
    let policy = scratch.read().unwrap();
    let settings = &policy.extensions.servers["github"];
    assert_eq!(settings.place, place);
    assert_eq!(settings.place.credentials(), [""; 0]);
    assert_eq!(settings.pinned()["url"], json!(GITHUB_MCP_URL));
    assert_eq!(settings.pinned()["github_connection"], json!(id));

    let table = format!("[mcp.github]\ngithub_connection = {id:?}\n");
    for extra in [
        "url = \"https://elsewhere.example/mcp\"",
        "command = [\"/usr/bin/false\"]",
        "token = \"OTHER_TOKEN\"",
    ] {
        let (_, problem) = bad_value(&format!("{table}{extra}"));
        assert_eq!(problem, "a GitHub connection can't take this setting");
    }
    let (key, _) = bad_value("[mcp.github]\ngithub_connection = \"not-a-reference\"\n");
    assert!(key.ends_with("github_connection"), "{key}");
}

#[test]
fn every_key_of_the_tables_is_read() {
    let scratch = Scratch::new();
    scratch.write_user(
        r#"
[mcp.github]
command = ["/usr/local/bin/github-mcp-server", "stdio", "~/github.json", "~"]
tools = { get_issue = "read", create_issue = "ask", add_comment = "free", delete_repo = "off" }
credentials = ["GITHUB_PERSONAL_ACCESS_TOKEN"]
hosts = ["api.github.example", "*.pages.example:443"]
workspace = "read"
read = ["~/.local/node", "/opt/data"]
timeout_s = 90

[mcp.issue-tracker_2]
url = "https://tracker.example/mcp?team=shop"
token = "TRACKER_KEY"
tools = ["list", "close"]

[search]
provider = "parallel"
key = "PARALLEL_API_KEY"

[notes]
propose = false

[[hooks]]
when = "before_call"
tools = ["shell", "github__create_issue"]
command = ["~/hooks/no-publish.sh", "--strict"]
timeout_s = 3600

[[project]]
path = "~/code/shop"
mcp = ["issue-tracker_2", "github"]
skills_off = ["pdf"]
hooks = [{ when = "after_call", tools = ["edit", "show"], command = ["/opt/hooks/format.sh"], read = ["/opt/formatter"], enabled = false }]
"#,
    );
    let home = |path: &str| scratch.home().join(path).to_str().unwrap().to_owned();

    let read = scratch.read().unwrap().extensions;

    let github = ServerSettings {
        place: ServerPlace::Local(LocalServer {
            command: vec![
                "/usr/local/bin/github-mcp-server".to_owned(),
                "stdio".to_owned(),
                home("github.json"),
                // Only a path under the home folder is expanded in an argument.
                "~".to_owned(),
            ],
            credentials: words(&["GITHUB_PERSONAL_ACCESS_TOKEN"]),
            hosts: words(&["api.github.example", "*.pages.example:443"]),
            workspace: ServerWorkspace::Read,
            read: vec![
                scratch.home().join(".local/node"),
                PathBuf::from("/opt/data"),
            ],
        }),
        tools: BTreeMap::from([
            ("get_issue".to_owned(), ToolWord::Read),
            ("create_issue".to_owned(), ToolWord::Ask),
            ("add_comment".to_owned(), ToolWord::Free),
            ("delete_repo".to_owned(), ToolWord::Off),
        ]),
        time_limit: Duration::from_secs(90),
    };
    let tracker = ServerSettings {
        place: ServerPlace::Hosted {
            url: "https://tracker.example/mcp?team=shop".parse().unwrap(),
            token: Some("TRACKER_KEY".to_owned()),
        },
        // A name with no word beside it asks.
        tools: BTreeMap::from([
            ("list".to_owned(), ToolWord::Ask),
            ("close".to_owned(), ToolWord::Ask),
        ]),
        time_limit: Duration::from_secs(60),
    };
    let expected = ExtensionSettings {
        servers: BTreeMap::from([
            ("github".to_owned(), github),
            ("issue-tracker_2".to_owned(), tracker),
        ]),
        project_servers: BTreeSet::from(["github".to_owned(), "issue-tracker_2".to_owned()]),
        skills_off: BTreeSet::from(["pdf".to_owned()]),
        skills_off_above: BTreeSet::new(),
        // Another test says what is in these.
        projects: read.projects.clone(),
        hooks: the_two_hooks(home("hooks/no-publish.sh")),
        search: Some(SearchSettings {
            enabled: true,
            provider: SearchService::Parallel,
            key: Some("PARALLEL_API_KEY".to_owned()),
        }),
        notes: NoteSettings { propose: false },
    };
    assert_eq!(read, expected);
}

#[test]
fn a_yes_covers_all_a_server_may_use_and_neither_its_tools_words_nor_its_time() {
    let pinned = |table: &str| {
        let scratch = Scratch::new();
        scratch.write_user(&format!("[mcp.made-up]\n{table}"));
        scratch.read().unwrap().extensions.servers["made-up"].pinned()
    };
    let local = "command = [\"/opt/serve\"]\ntools = [\"look\"]\n";
    let approved = pinned(local);
    let keys: Vec<&str> = approved.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["command", "credentials", "hosts", "read", "workspace"]
    );
    for wider in [
        "credentials = [\"A_TOKEN\"]\n",
        "hosts = [\"api.example\"]\n",
        "workspace = \"write\"\n",
        "read = [\"/opt/data\"]\n",
    ] {
        assert_ne!(pinned(&format!("{local}{wider}")), approved, "{wider}");
    }
    let other_program = "command = [\"/opt/other\"]\ntools = [\"look\"]\n";
    assert_ne!(pinned(other_program), approved);
    let same = "command = [\"/opt/serve\"]\ntools = { look = \"free\", more = \"ask\" }\n\
                timeout_s = 90\n";
    assert_eq!(pinned(same), approved);

    let hosted = "url = \"https://one.example/mcp\"\ntoken = \"A_TOKEN\"\ntools = [\"look\"]\n";
    for changed in ["two.example", "B_TOKEN"] {
        let was = if changed == "B_TOKEN" {
            "A_TOKEN"
        } else {
            "one.example"
        };
        assert_ne!(pinned(&hosted.replace(was, changed)), pinned(hosted));
    }
}

#[test]
fn another_projects_servers_and_hooks_stay_out() {
    let scratch = Scratch::new();
    scratch.write_user(
        r#"
[mcp.github]
command = ["/opt/github"]

[[project]]
path = "~/code/shop2"
mcp = ["github"]
hooks = [{ when = "after_call", tools = ["edit"], command = ["/opt/format"] }]
"#,
    );
    let here = scratch.read().unwrap().extensions;
    assert_eq!(here.project_servers, BTreeSet::new());
    assert_eq!(here.hooks, []);
    // The server itself is known everywhere, so it can be reviewed from any folder.
    let ServerPlace::Local(github) = &here.servers["github"].place else {
        panic!("a command makes a local server");
    };
    assert_eq!(github.workspace, ServerWorkspace::None);

    let there = scratch
        .read_for(&scratch.home().join("code/shop2"))
        .unwrap()
        .extensions;
    assert_eq!(there.project_servers, BTreeSet::from(["github".to_owned()]));
    assert_eq!(there.hooks.len(), 1);
}

#[test]
fn the_deepest_folder_that_names_a_server_decides_whether_it_is_on() {
    let scratch = Scratch::new();
    let shop = scratch.workspace();
    let servers_on = |tables: &[(&str, &str)]| {
        let tables = tables
            .iter()
            .map(|(folder, lines)| format!("[[project]]\npath = \"{folder}\"\n{lines}\n"));
        let servers = "[mcp.docs]\ncommand = [\"/opt/docs\"]\n\
                       [mcp.github]\ncommand = [\"/opt/github\"]\n";
        scratch.write_user(&(servers.to_owned() + &String::from_iter(tables)));
        let policy = scratch.read_for(&shop).unwrap();
        Vec::from_iter(policy.extensions.project_servers)
    };
    let both = r#"mcp = ["docs", "github"]"#;
    let no_docs = r#"mcp_off = ["docs"]"#;

    // The order of the tables in the file changes nothing.
    for tables in [
        [("~/code", both), ("~/code/shop", no_docs)],
        [("~/code/shop", no_docs), ("~/code", both)],
    ] {
        assert_eq!(servers_on(&tables), ["github"]);
    }
    assert_eq!(
        servers_on(&[("~/code", no_docs), ("~/code/shop", both)]),
        ["docs", "github"]
    );
    let on_and_off = format!("{both}\n{no_docs}");
    assert_eq!(servers_on(&[("~/code/shop", &on_and_off)]), ["github"]);
    // A table for another project says nothing about this one.
    assert_eq!(
        servers_on(&[("~/code", both), ("~/code/shop2", no_docs)]),
        ["docs", "github"]
    );
}

#[test]
fn the_search_is_on_or_off_only_when_the_file_has_its_table() {
    let scratch = Scratch::new();
    let search = |text: &str| {
        scratch.write_user(text);
        scratch.read().unwrap().extensions.search
    };
    let settings = |enabled| SearchSettings {
        enabled,
        provider: SearchService::Parallel,
        key: None,
    };

    assert_eq!(search(""), None);
    assert_eq!(
        search("[search]\nprovider = \"parallel\"\n"),
        Some(settings(true))
    );
    assert_eq!(search("[search]\nenabled = true\n"), Some(settings(true)));
    assert_eq!(search("[search]\nenabled = false\n"), Some(settings(false)));
}

#[test]
fn the_model_can_ask_explorers_only_when_the_users_file_has_their_table() {
    for (text, on) in [
        ("", false),
        ("[explore]\n", true),
        ("[explore]\nenabled = true\n", true),
        ("[explore]\nenabled = false\n", false),
    ] {
        let scratch = Scratch::new();
        scratch.write_user(text);
        assert_eq!(scratch.read().unwrap().explore, on, "{text}");
    }
}

#[test]
fn the_advisor_is_the_one_the_users_file_names_out_of_reach_of_commands() {
    for (more, enabled) in [("", true), ("enabled = false\n", false)] {
        let scratch = Scratch::new();
        scratch.write_user(&format!(
            "[advisor]\nprofile = \"/srv/advisor.toml\"\n{more}"
        ));
        let expected = AdvisorSettings {
            profile: "/srv/advisor.toml".into(),
            enabled,
        };
        assert_eq!(scratch.read().unwrap().advisor, Some(expected));
    }
    let scratch = Scratch::new();
    let writable = "[advisor]\nprofile = \"/srv/data/advisor.toml\"\n\
                    [[project]]\npath = \"/\"\nwritable = [\"/srv/data\"]\n";
    scratch.write_user(writable);
    let error = scratch.read().unwrap_err();
    assert!(
        matches!(&error, PolicyError::BadValue { key, .. } if key == "advisor.profile"),
        "{error}"
    );
}

#[test]
fn the_inspector_is_the_one_the_users_file_names_out_of_reach_of_commands() {
    let named = "[inspect]\nprofile = \"/srv/data/inspector.toml\"\n";
    let scratch = Scratch::new();
    scratch.write_user(named);
    let inspector = scratch.read().unwrap().inspector;
    assert_eq!(inspector, Some("/srv/data/inspector.toml".into()));

    let writable = "[[project]]\npath = \"/\"\nwritable = [\"/srv/data\"]\n";
    scratch.write_user(&format!("{named}{writable}"));
    let error = scratch.read().unwrap_err();
    assert!(
        matches!(&error, PolicyError::BadValue { key, .. } if key == "inspect.profile"),
        "{error}"
    );
}

#[test]
fn a_repository_cannot_add_a_server_a_hook_a_search_a_helper_or_a_note_setting() {
    for (key, text) in [
        ("mcp", "[mcp.github]\ncommand = [\"/opt/github\"]\n"),
        (
            "hooks",
            "[[hooks]]\nwhen = \"after_call\"\ntools = [\"shell\"]\ncommand = [\"/opt/x\"]\n",
        ),
        ("search", "[search]\nprovider = \"parallel\"\n"),
        ("notes", "[notes]\npropose = true\n"),
        ("explore", "[explore]\nenabled = true\n"),
        ("advisor", "[advisor]\nprofile = \"/srv/a.toml\"\n"),
        ("inspect", "[inspect]\nprofile = \"/srv/a.toml\"\n"),
    ] {
        let scratch = Scratch::new();
        scratch.write_project(text);
        assert!(
            matches!(
                scratch.read(),
                Err(PolicyError::ProjectFileAllows { key: found, .. }) if found == key
            ),
            "{key} was taken"
        );
    }
}

#[test]
fn a_program_that_downloads_what_it_runs_is_refused_with_what_to_do() {
    for command in [
        r#"["npx", "-y", "made-up-server"]"#,
        r#"["/usr/bin/npx", "made-up-server"]"#,
        r#"["uvx", "made-up-server"]"#,
        r#"["npm", "--yes", "exec", "made-up-server"]"#,
        r#"["/usr/bin/pnpm", "dlx", "made-up-server"]"#,
        r#"["uv", "tool", "run", "made-up-server"]"#,
        r#"["pipx", "run", "made-up-server"]"#,
        r#"["yarn", "dlx", "made-up-server"]"#,
        // What this starts is named in another file, which no yes covers.
        r#"["/usr/bin/npm", "start"]"#,
        r#"["/opt/bun", "--silent", "x", "made-up-server"]"#,
        r#"["/opt/deno", "run", "--allow-net", "npm:made-up-server"]"#,
        r#"["/opt/deno", "run", "--config", "/srv/deno.json", "jsr:@made-up/server"]"#,
        r#"["/opt/deno", "run", "https://made-up.example/server.ts"]"#,
        r#"["/opt/deno", "http://made-up.example/server.ts"]"#,
        r#"["/opt/deno", "run", "-c", "deno.json", "https://made-up.example/server.ts"]"#,
        r#"["/opt/deno", "run", "--import-map=https://made-up.example/map.json", "/srv/x.ts"]"#,
        r#"["/opt/deno", "x", "made-up-server"]"#,
        r#"["/opt/dx", "made-up-server"]"#,
        r#"["/opt/deno", "task", "serve"]"#,
    ] {
        let (key, problem) = bad_value(&format!("[mcp.made-up]\ncommand = {command}\n"));
        assert_eq!(key, "mcp.made-up.command[0]");
        assert!(problem.contains("downloads the code it runs"), "{problem}");
        assert!(
            problem.contains("install the package at a fixed version"),
            "{problem}"
        );
    }
    for command in [
        r#"["docker", "run", "-i", "ghcr.example/server"]"#,
        r#"["/usr/bin/podman", "run", "server"]"#,
    ] {
        let (_, problem) = bad_value(&format!("[mcp.made-up]\ncommand = {command}\n"));
        assert!(problem.contains("in a container"), "{problem}");
    }
    let (_, problem) = bad_value("[mcp.made-up]\ncommand = [\"/usr/bin/env\", \"npx\"]\n");
    assert!(problem.contains("give the path of that one"), "{problem}");

    let scratch = Scratch::new();
    for command in [
        r#"["/opt/bun", "/srv/x", "x"]"#,
        r#"["/opt/deno", "run", "/srv/x.ts", "https://made-up.example"]"#,
        r#"["/opt/deno", "run", "--allow-net", "/srv/x.ts", "task"]"#,
    ] {
        scratch.write_user(&format!("[mcp.made-up]\ncommand = {command}\n"));
        assert!(scratch.read().is_ok(), "{command}");
    }
}

#[test]
fn a_credential_of_a_server_or_the_search_is_never_passed_to_commands() {
    for table in [
        "[mcp.made-up]\ncommand = [\"/opt/server\"]\ncredentials = [\"OTHER\", \"TRACKER_LOGIN\"]\n",
        "[mcp.made-up]\nurl = \"https://tracker.example\"\ntoken = \"TRACKER_LOGIN\"\n",
        "[search]\nprovider = \"parallel\"\nkey = \"TRACKER_LOGIN\"\n",
    ] {
        let pass = "[environment]\npass = [\"LANG\", \"TRACKER_LOGIN\"]\n";
        let (key, problem) = bad_value(&format!("{pass}{table}"));
        assert_eq!(key, "environment.pass[1]");
        assert!(problem.contains("commands never get those"), "{problem}");
    }
}

#[test]
fn a_server_needs_one_place_and_only_the_keys_that_go_with_it() {
    let start = "[mcp.made-up]\n";
    let local = "command = [\"/opt/server\"]\n";
    let hosted = "url = \"https://made-up.example\"\n";
    for (lines, key) in [
        (String::new(), "command"),
        (format!("{local}{hosted}"), "command"),
        ("command = []\n".to_owned(), "command"),
        (format!("{local}token = \"KEY\"\n"), "token"),
        (format!("{hosted}credentials = []\n"), "credentials"),
        (format!("{hosted}hosts = []\n"), "hosts"),
        (format!("{hosted}workspace = \"none\"\n"), "workspace"),
        (format!("{hosted}read = []\n"), "read"),
    ] {
        let (found, _) = bad_value(&format!("{start}{lines}"));
        assert_eq!(found, format!("mcp.made-up.{key}"), "{lines}");
    }
}

#[test]
fn a_value_no_server_can_use_is_refused_by_its_key() {
    let local = "command = [\"/opt/server\"]\n";
    for (lines, key) in [
        ("command = [\"server\"]\n".to_owned(), "command[0]"),
        (
            "command = [\"/opt/server\", \"a\\u0000b\"]\n".to_owned(),
            "command[1]",
        ),
        (
            format!("{local}credentials = [\"FINE\", \"not-a-name\"]\n"),
            "credentials[1]",
        ),
        (
            format!("{local}hosts = [\"https://x.example\"]\n"),
            "hosts[0]",
        ),
        (format!("{local}read = [\"data\"]\n"), "read[0]"),
        (format!("{local}timeout_s = 0\n"), "timeout_s"),
        (format!("{local}timeout_s = 3601\n"), "timeout_s"),
        ("url = \"http://made-up.example\"\n".to_owned(), "url"),
        // A name can lead anywhere, and the last is not on this machine.
        ("url = \"http://localhost:9000\"\n".to_owned(), "url"),
        ("url = \"http://192.168.0.9:9000\"\n".to_owned(), "url"),
        ("url = \"ftp://127.0.0.1\"\n".to_owned(), "url"),
        (
            "url = \"http://127.0.0.1:9000\"\ntoken = \"A_TOKEN\"\n".to_owned(),
            "token",
        ),
        ("url = \"https://user@made-up.example\"\n".to_owned(), "url"),
        ("url = \"https://:pw@made-up.example\"\n".to_owned(), "url"),
        ("url = \"https://made-up.example#key\"\n".to_owned(), "url"),
        (
            "url = \"https://made-up.example?team=shop&api_key=1\"\n".to_owned(),
            "url",
        ),
        ("url = \"made-up.example\"\n".to_owned(), "url"),
        (
            "url = \"https://made-up.example\"\ntoken = \"sk-1\"\n".to_owned(),
            "token",
        ),
    ] {
        let (found, _) = bad_value(&format!("[mcp.made-up]\n{lines}"));
        assert_eq!(found, format!("mcp.made-up.{key}"), "{lines}");
    }
}

#[test]
fn a_server_on_this_machine_can_be_reached_without_https() {
    for url in ["http://127.0.0.1:9000/mcp", "http://[::1]:9000/mcp"] {
        let scratch = Scratch::new();
        scratch.write_user(&format!("[mcp.made-up]\nurl = \"{url}\"\n"));
        let servers = scratch.read().unwrap().extensions.servers;
        let ServerPlace::Hosted { url: read, token } = &servers["made-up"].place else {
            panic!("an address makes a hosted server");
        };
        assert_eq!((read.as_str(), token), (url, &None));
    }
}

#[test]
fn a_credential_pasted_where_a_name_belongs_is_not_printed() {
    let pasted = "ghp_madeupmadeupmadeupmadeupmadeup12";
    for text in [
        format!("[mcp.x]\ncommand = [\"/opt/x\"]\ncredentials = [\"{pasted}\"]\n"),
        format!("[mcp.x]\nurl = \"https://x.example\"\ntoken = \"{pasted}\"\n"),
        format!("[mcp.x]\nurl = \"https://{pasted}@x.example\"\n"),
        format!("[search]\nprovider = \"parallel\"\nkey = \"{pasted}\"\n"),
        format!("[search]\nprovider = \"{pasted}\"\n"),
        format!("[mcp.x]\ncommand = [\"/opt/x\"]\ntools = {{ get = \"{pasted}\" }}\n"),
    ] {
        let scratch = Scratch::new();
        scratch.write_user(&text);
        let error = scratch.read().unwrap_err().to_string();
        assert!(!error.contains("madeup"), "{error}");
    }
}

#[test]
fn names_are_refused_when_two_tools_could_share_one_or_a_provider_would_refuse_it() {
    for name in [
        "a__b", "a_", "_a", "-a", "a-", "A", "a.b", "\"\"", "\"a b\"",
    ] {
        let (key, _) = bad_value(&format!("[mcp.{name}]\ncommand = [\"/opt/x\"]\n").replace(
            // A dot makes a table in a table unless the name is quoted.
            "a.b", "\"a.b\"",
        ));
        assert_eq!(key, "mcp, entry 0", "{name}");
    }

    let longest = "t".repeat(64 - "made-up__".len());
    let with_tool =
        |tool: &str| format!("[mcp.made-up]\ncommand = [\"/opt/x\"]\ntools = [\"{tool}\"]\n");
    for tool in ["", "a.b", "a b", "é", &format!("{longest}t")] {
        let (key, _) = bad_value(&with_tool(tool));
        assert_eq!(key, "mcp.made-up.tools, entry 0", "{tool}");
    }
    let scratch = Scratch::new();
    scratch.write_user(&with_tool(&longest));
    assert!(scratch.read().is_ok());
    assert_eq!(offered_tool_name("made-up", &longest).len(), 64);
}

#[test]
fn a_hook_must_name_tools_that_exist_and_a_program() {
    let hook = |tools: &str, command: &str| {
        format!(
            "[mcp.github]\ncommand = [\"/opt/github\"]\ntools = [\"get_issue\"]\n\
             [[hooks]]\nwhen = \"before_call\"\ntools = {tools}\ncommand = {command}\n"
        )
    };
    let fine = r#"["/opt/guard"]"#;
    for (tools, command, key) in [
        ("[]", fine, "hooks[0].tools"),
        (r#"["shell", "Shell"]"#, fine, "hooks[0].tools[1]"),
        (r#"["github__get_isue"]"#, fine, "hooks[0].tools[0]"),
        (r#"["gitlab__get_issue"]"#, fine, "hooks[0].tools[0]"),
        (r#"["shell"]"#, "[]", "hooks[0].command"),
        (r#"["shell"]"#, r#"["guard.sh"]"#, "hooks[0].command[0]"),
        (r#"["shell"]"#, r#"["npx", "guard"]"#, "hooks[0].command[0]"),
    ] {
        assert_eq!(bad_value(&hook(tools, command)).0, key);
    }

    let scratch = Scratch::new();
    scratch.write_user(&hook(
        r#"["edit", "web_search", "web_fetch", "propose_note", "explore", "github__get_issue"]"#,
        fine,
    ));
    assert_eq!(scratch.read().unwrap().extensions.hooks.len(), 1);
}

#[test]
fn a_project_table_that_does_not_apply_is_still_checked() {
    let project = "[[project]]\npath = \"~/elsewhere\"\n";
    let (key, _) = bad_value(&format!("{project}mcp = [\"github\"]\n"));
    assert_eq!(key, "project[0].mcp[0]");
    let (key, _) = bad_value(&format!("{project}mcp_off = [\"github\"]\n"));
    assert_eq!(key, "project[0].mcp_off[0]");
    let (key, _) = bad_value(&format!(
        "{project}hooks = [{{ when = \"after_call\", tools = [\"edit\"], command = [] }}]\n"
    ));
    assert_eq!(key, "project[0].hooks[0].command");
}

#[test]
fn what_commands_may_write_beside_a_server_is_known_wherever_the_workspace_is() {
    let scratch = Scratch::new();
    let home = scratch.home();
    for folder in [
        "code/shop",
        "code/tools",
        "code/tools/deep",
        "site",
        "all",
        "shop-data",
        "tools-data",
        "deep-data",
        "site-data",
    ] {
        fs::create_dir_all(home.join(folder)).unwrap();
    }
    std::os::unix::fs::symlink(home.join("code"), home.join("work")).unwrap();
    scratch.write_user(
        r#"
mcp = { github = { command = ["/opt/github"] }, wiki = { command = ["/opt/wiki"] }, idle = { command = ["/opt/idle"] } }

[[project]]
path = "~/work"
mcp = ["wiki"]
writable = ["~/all", "~/not-there"]

[[project]]
path = "~/code/shop"
mcp = ["github"]
writable = ["~/shop-data"]

[[project]]
path = "~/code/tools"
mcp_off = ["wiki"]
writable = ["~/tools-data"]

[[project]]
path = "~/code/tools/deep"
writable = ["~/deep-data"]

[[project]]
path = "~/site"
mcp = ["github"]
writable = ["~/site-data"]
"#,
    );
    let read = scratch.read().unwrap().extensions;
    let home = home.canonicalize().unwrap();
    let written = |server: &str| {
        let folders = read.written_beside(server);
        let inside = folders.iter().map(|path| path.strip_prefix(&home).unwrap());
        let inside = inside.map(|path| path.display().to_string());
        inside.collect::<Vec<_>>()
    };

    // The table of the folder above applies in the shop too, by the other name of that folder.
    assert_eq!(
        written("github"),
        ["all", "code/shop", "shop-data", "site", "site-data"]
    );
    // No session with the wiki may write what only the tools' tables list.
    assert_eq!(written("wiki"), ["all", "code", "code/shop", "shop-data"]);
    assert_eq!(written("idle"), [""; 0]);
    let projects: Vec<_> = read.projects_with("github").collect();
    assert_eq!(
        projects,
        [
            scratch.home().join("code/shop"),
            scratch.home().join("site")
        ]
    );
}
