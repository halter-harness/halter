//! Changes one setting at a time in made-up policy files.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::collections::BTreeSet;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::policy::{
    AdvisorSettings, ChangeError, ChangeOutcome, LocalServer, Policy, PolicyChange, ServerPlace,
    ServerWorkspace, change_policy, read_policy,
};
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;

/// A scratch folder with a home folder and a workspace `home/work/shop`, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "policy-change-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("home/work/shop")).unwrap();
        fs::create_dir_all(path.join("home/work/blog")).unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    fn with(text: &str) -> Scratch {
        let scratch = Scratch::new();
        fs::create_dir_all(scratch.home().join(".halter")).unwrap();
        fs::write(scratch.file(), text).unwrap();
        scratch
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn workspace(&self) -> PathBuf {
        self.home().join("work/shop")
    }

    fn file(&self) -> PathBuf {
        self.home().join(".halter/policy.toml")
    }

    fn text(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }

    fn read_in(&self, workspace: &Path) -> Policy {
        read_policy(Some(&self.file()), workspace, Some(&self.home())).unwrap()
    }

    fn read(&self) -> Policy {
        self.read_in(&self.workspace())
    }

    async fn change_shown(
        &self,
        shown: &Policy,
        change: &PolicyChange,
    ) -> Result<ChangeOutcome, ChangeError> {
        let home = self.home();
        let workspace = self.workspace();
        change_policy(
            &self.file(),
            &workspace,
            Some(&home),
            shown,
            change,
            &clock(),
        )
        .await
    }

    async fn change(&self, change: &PolicyChange) -> Result<ChangeOutcome, ChangeError> {
        self.change_shown(&self.read(), change).await
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the build's temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap())
}

fn server(name: &str, on: bool) -> PolicyChange {
    PolicyChange::Server {
        name: name.to_owned(),
        on,
    }
}

fn tool(tool: &str, word: ToolWord) -> PolicyChange {
    PolicyChange::Tool {
        server: "github".to_owned(),
        tool: tool.to_owned(),
        word,
    }
}

fn named_advisor(profile: impl Into<PathBuf>) -> PolicyChange {
    PolicyChange::NamedAdvisor(AdvisorSettings {
        profile: profile.into(),
        enabled: true,
    })
}

/// The first hook that counts in the workspace, switched on or off.
fn first_hook(scratch: &Scratch, on: bool) -> PolicyChange {
    PolicyChange::Hook {
        hook: scratch.read().extensions.hooks[0].pinned(),
        on,
    }
}

/// Makes `change` in a file that holds `before`, and checks that it then holds `after` and that a
/// new session would read the policy that was given back.
async fn assert_change(before: &str, change: PolicyChange, after: &str) {
    let scratch = Scratch::with(before);
    let outcome = scratch.change(&change).await;
    let outcome = outcome.unwrap_or_else(|error| panic!("{error}, in:\n{before}"));
    assert_eq!(scratch.text(), after, "{change:?} in:\n{before}");
    assert_eq!(outcome, ChangeOutcome::Written(scratch.read()));
}

const SERVERS: &str = r#"
[mcp.github]
url = "https://mcp.github.example"

[mcp.docs]
url = "https://docs.example"

[mcp.db]
url = "https://db.example"
"#;

#[tokio::test]
async fn three_changes_leave_every_other_line_and_comment_as_it_was() {
    let before = r#"# My rules for every project.
when_asked = "ask"                    # I answer

[mcp.docs]
url = "https://docs.example"          # hosted

[mcp.github]
command = ["/usr/local/bin/github-mcp-server", "stdio"]
tools = { get_issue = "read", create_issue = "ask" }   # two are enough

# the shop needs GitHub
[[project]]
path = "~/work/shop"
mcp = [
  "github",   # issues
  "docs",     # the library's manual
]
# the end
"#;
    let scratch = Scratch::with(before);
    for change in [
        server("docs", false),
        tool("create_issue", ToolWord::Free),
        PolicyChange::Search(true),
    ] {
        scratch.change(&change).await.unwrap();
    }
    let after = before
        .replace(r#"create_issue = "ask""#, r#"create_issue = "free""#)
        .replace(
            "]\n# the end\n",
            "]\nmcp_off = [\"docs\"]\n# the end\n\n[search]\nenabled = true\n",
        );
    assert_eq!(scratch.text(), after);

    scratch.change(&server("docs", true)).await.unwrap();
    assert_eq!(
        scratch.text(),
        after.replace(r#"mcp_off = ["docs"]"#, "mcp_off = []")
    );
}

#[tokio::test]
async fn a_value_is_changed_in_its_place_in_every_layout() {
    for (before, change, after) in [
        (
            "when_asked   =   'ask' # me\r\n\r\n[files]\r\nhidden = []\r\n",
            PolicyChange::WhenAsked(WhenAsked::Refuse),
            "when_asked   =   \"refuse\" # me\r\n\r\n[files]\r\nhidden = []\r\n",
        ),
        (
            "sandbox = \"os\"\n\n# hosts\n[network]\nallowed_hosts = []\n",
            PolicyChange::WhenAsked(WhenAsked::Wait),
            "sandbox = \"os\"\nwhen_asked = \"wait\"\n\n# hosts\n[network]\nallowed_hosts = []\n",
        ),
        (
            "[checkpoints]\nenabled = true # always\n# a month\n# keep_days = 30\n\n[files]\n",
            PolicyChange::Checkpoints(false),
            "[checkpoints]\nenabled = false # always\n# a month\n# keep_days = 30\n\n[files]\n",
        ),
        (
            "[checkpoints]\nenabled = true # always\n\n# files\n[files]\n",
            PolicyChange::CheckpointDays(90),
            "[checkpoints]\nenabled = true # always\nkeep_days = 90\n\n# files\n[files]\n",
        ),
        (
            "sandbox = \"os\"\n\n[files]\nhidden = []\n",
            PolicyChange::WaitForModel(180),
            "sandbox = \"os\"\nwait_for_model_minutes = 180\n\n[files]\nhidden = []\n",
        ),
        (
            "checkpoints = { keep_days = 30, max_file_mb = 5 } # small\n",
            PolicyChange::CheckpointDays(7),
            "checkpoints = { keep_days = 7, max_file_mb = 5 } # small\n",
        ),
        (
            "search.provider = \"parallel\"\nsearch.enabled = false\n",
            PolicyChange::Search(true),
            "search.provider = \"parallel\"\nsearch.enabled = true\n",
        ),
        (
            "[files]\nhidden = [] # none",
            PolicyChange::Search(false),
            "[files]\nhidden = [] # none\n\n[search]\nenabled = false\n",
        ),
        (
            "[notes]\npropose = true # at most three\n",
            PolicyChange::NoteProposals(false),
            "[notes]\npropose = false # at most three\n",
        ),
        (
            "[notes]\npropose = true\n",
            PolicyChange::Explorers(true),
            "[notes]\npropose = true\n\n[explore]\nenabled = true\n",
        ),
        (
            "[explore] # helpers\n",
            PolicyChange::Explorers(false),
            "[explore] # helpers\nenabled = false\n",
        ),
        (
            "[advisor]\nprofile = \"/srv/advisor.toml\"\n",
            PolicyChange::Advisor(false),
            "[advisor]\nprofile = \"/srv/advisor.toml\"\nenabled = false\n",
        ),
        (
            "# mine\n",
            named_advisor("/srv/advisor.toml"),
            "# mine\n\n[advisor]\nprofile = \"/srv/advisor.toml\"\nenabled = true\n",
        ),
        (
            "[advisor]\nprofile = \"/srv/old.toml\" # strong\nenabled = false # for now\n",
            named_advisor("/srv/advisor.toml"),
            "[advisor]\nprofile = \"/srv/advisor.toml\" # strong\nenabled = true # for now\n",
        ),
        (
            "[rules] # mine\nask = []\n",
            PolicyChange::OnlyLocal(true),
            "[rules] # mine\nask = []\nlocal_only = true\n",
        ),
        (
            "[rules]\nlocal_only = true # at work\n",
            PolicyChange::OnlyLocal(false),
            "[rules]\nlocal_only = false # at work\n",
        ),
    ] {
        assert_change(before, change, after).await;
    }
}

/// Switches the first hook of a file that holds `before` off and then on, and checks what it holds
/// after each.
async fn assert_hook_switches(before: &str, off: &str, on: &str) {
    let scratch = Scratch::with(before);
    for (is_on, after) in [(false, off), (true, on)] {
        let change = first_hook(&scratch, is_on);
        let outcome = scratch.change(&change).await;
        let outcome = outcome.unwrap_or_else(|error| panic!("{error}, in:\n{before}"));
        assert_eq!(scratch.text(), after);
        assert_eq!(outcome, ChangeOutcome::Written(scratch.read()));
        let again = scratch.change(&change).await.unwrap();
        assert_eq!(again, ChangeOutcome::NotWritten(scratch.read()));
    }
}

const GUARD: &str = r#"when = "before_call"
tools = ["shell"]
command = ["~/hooks/guard.sh"]   # mine
"#;

#[tokio::test]
async fn a_hook_is_switched_in_its_own_table_in_every_layout() {
    let other = GUARD.replace("guard.sh", "other.sh");
    let file = |enabled: &str| {
        format!("# all\n[[hooks]]\n{GUARD}{enabled}\n# next\n[[hooks]]\n{other}\n[files]\n")
    };
    let (off, on) = (file("enabled = false\n"), file("enabled = true\n"));
    assert_hook_switches(&file(""), &off, &on).await;
    let limit = |enabled: &str| file(&format!("timeout_s = 5\nenabled   =   {enabled} # slow\n"));
    assert_hook_switches(&limit("true"), &limit("false"), &limit("true")).await;

    let line = |enabled: &str| {
        format!(
            "hooks = [\n  {{ when = \"after_call\", tools = [\"edit\"], command = [\"/opt/format.sh\"]{enabled} }}, # tidy\n  {{ when = \"after_call\", tools = [\"edit\"], command = [\"/opt/lint.sh\"] }},\n]\n"
        )
    };
    let (off, on) = (line(", enabled = false"), line(", enabled = true"));
    assert_hook_switches(&line(""), &off, &on).await;

    let mine = |enabled: &str| {
        format!("[[project]]\npath = \"~/work\"\n\n[[project.hooks]]\n{GUARD}{enabled}\n[files]\n")
    };
    let (off, on) = (mine("enabled = false\n"), mine("enabled = true\n"));
    assert_hook_switches(&mine(""), &off, &on).await;
}

#[tokio::test]
async fn a_hook_is_turned_off_in_each_table_that_counts_here_and_on_in_the_closest() {
    let here = |path: &str, enabled: &str| {
        format!("[[project]]\npath = \"{path}\"\n[[project.hooks]]\n{GUARD}{enabled}\n")
    };
    let file = |all: &str, shop: &str| {
        format!(
            "[[hooks]]\n{GUARD}{all}\n{}{}{}",
            here("~/work/shop", shop),
            here("~/work/blog", ""),
            here("~/work/gone", ""),
        )
    };
    let off = file("enabled = false\n", "enabled = false\n");
    let on = file("enabled = false\n", "enabled = true\n");
    assert_hook_switches(&file("", ""), &off, &on).await;
    // It was off in every other project, and stays so.
    let half = file("enabled = false\n", "");
    assert_hook_switches(&half, &off, &on).await;

    let nested = |above: &str, shop: &str| here("~/work", above) + &here("~/work/shop", shop);
    let off = nested("enabled = false\n", "enabled = false\n");
    let on = nested("enabled = false\n", "enabled = true\n");
    assert_hook_switches(&nested("", ""), &off, &on).await;
}

#[tokio::test]
async fn a_hook_that_is_no_longer_in_the_file_is_not_switched() {
    let scratch = Scratch::with(&format!("[[hooks]]\n{GUARD}"));
    let (shown, change) = (scratch.read(), first_hook(&scratch, false));
    let theirs = format!("[[hooks]]\n{}", GUARD.replace("guard.sh", "other.sh"));
    fs::write(scratch.file(), &theirs).unwrap();
    let outcome = scratch.change_shown(&shown, &change).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::NotWritten(scratch.read()));
    assert_eq!(scratch.text(), theirs);
}

#[tokio::test]
async fn a_tools_word_is_set_in_a_table_and_in_a_list_of_names() {
    let head = "[mcp.github]\nurl = \"https://mcp.github.example\"\n";
    for (before, after) in [
        (
            "tools = { get = \"read\", push = \"ask\" } # both\n",
            "tools = { get = \"read\", push = \"off\" } # both\n",
        ),
        (
            "tools = [\"get\", \"push\"] # both\n",
            "tools = { get = \"ask\", push = \"off\" } # both\n",
        ),
        ("tools = {}\n", "tools = { push = \"off\" }\n"),
        (
            "tools = { get = \"read\" }\n",
            "tools = { get = \"read\", push = \"off\" }\n",
        ),
        ("", "tools = { push = \"off\" }\n"),
        (
            "\n[mcp.github.tools]\n# writes\npush = \"ask\" # careful\n",
            "\n[mcp.github.tools]\n# writes\npush = \"off\" # careful\n",
        ),
    ] {
        let change = tool("push", ToolWord::Off);
        assert_change(
            &format!("{head}{before}"),
            change,
            &format!("{head}{after}"),
        )
        .await;
    }
}

#[tokio::test]
async fn a_name_goes_on_a_line_like_the_others_and_every_comment_stays_with_its_name() {
    for (before, after) in [
        ("[]", r#"["docs"]"#),
        ("[ ]", r#"[ "docs" ]"#),
        ("[\n  # none\n]", "[\n  # none\n  \"docs\"\n]"),
        (r#"["db"]"#, r#"["db", "docs"]"#),
        (r#"[ "db" ]"#, r#"[ "db", "docs" ]"#),
        (r#"["db",]"#, r#"["db", "docs",]"#),
        ("[\n    \"db\",\n]", "[\n    \"db\",\n    \"docs\",\n]"),
        (
            "[\n  \"db\"   # rows\n]",
            "[\n  \"db\",   # rows\n  \"docs\"\n]",
        ),
        (
            "[\n  \"db\",   # rows\n  # more to come\n]",
            "[\n  \"db\",   # rows\n  \"docs\",\n  # more to come\n]",
        ),
        ("[\n  \"db\"]", "[\n  \"db\",\n  \"docs\"]"),
        ("[\"db\", # rows\n]", "[\"db\", # rows\n  \"docs\",\n]"),
    ] {
        let file = |list: &str| {
            format!(
                "[[project]]\npath = \"~/work/shop\"\nmcp = [\"docs\"]\nmcp_off = {list} # off\n{SERVERS}"
            )
        };
        assert_change(&file(before), server("docs", false), &file(after)).await;
    }
}

#[tokio::test]
async fn a_name_leaves_with_the_comment_on_its_own_line_and_no_other() {
    for (before, after) in [
        (r#"["docs"]"#, "[]"),
        (r#"["docs", "db"]"#, r#"["db"]"#),
        (r#"["db", "docs"]"#, r#"["db"]"#),
        (r#"[ "db", "docs" ]"#, r#"[ "db" ]"#),
        (r#"["db", "docs", "github"]"#, r#"["db", "github"]"#),
        (r#"["docs", "db", "docs"]"#, r#"["db"]"#),
        ("[\n  \"docs\", # a manual\n]", "[\n]"),
        (
            "[\n  \"db\", # rows\n  # a manual\n  \"docs\", # hosted\n  # issues\n  \"github\", # last\n]",
            "[\n  \"db\", # rows\n  # a manual\n  # issues\n  \"github\", # last\n]",
        ),
        (
            "[\n  \"docs\", # a manual\n  \"db\", # rows\n]",
            "[\n  \"db\", # rows\n]",
        ),
        (
            "[\n  \"db\", # rows\n  \"docs\" # a manual\n]",
            "[\n  \"db\" # rows\n]",
        ),
        ("[\n  \"db\", # rows\n  \"docs\"]", "[\n  \"db\" # rows\n]"),
        (
            "[\"db\", \"docs\", # both\n  \"github\"]",
            "[\"db\", # both\n  \"github\"]",
        ),
        ("[\n  \"docs\", \"db\" # both\n]", "[\n  \"db\" # both\n]"),
        ("[\"docs\", # slow\n]", "[ # slow\n]"),
        ("[\n  \"docs\", \"db\",\n]", "[\n  \"db\",\n]"),
        ("[\n  \"db\",\n  \"docs\"]", "[\n  \"db\"]"),
        (
            "[\"db\", # rows\n  \"docs\", \"github\"]",
            "[\"db\", # rows\n  \"github\"]",
        ),
    ] {
        let file = |list: &str| {
            format!(
                "[[project]]\npath = \"~/work/shop\"\nmcp = [\"docs\"]\nmcp_off = {list} # off\n{SERVERS}"
            )
        };
        assert_change(&file(before), server("docs", true), &file(after)).await;
    }
}

#[tokio::test]
async fn a_server_is_switched_in_this_project_alone() {
    let above = format!("[[project]]\npath = \"~/work\"\nmcp = [\"docs\"]\n{SERVERS}");
    let shop = "\n[[project]]\npath = \"~/work/shop\"\n";
    let off = format!("{above}{shop}mcp_off = [\"docs\"]\n");
    assert_change(&above, server("docs", false), &off).await;
    assert_change(
        &off,
        server("docs", true),
        &off.replace("mcp_off = [\"docs\"]", "mcp_off = []"),
    )
    .await;
    let on = format!("{above}{shop}mcp = [\"db\"]\n");
    assert_change(&above, server("db", true), &on).await;

    let scratch = Scratch::with(&off);
    let blog = scratch.read_in(&scratch.home().join("work/blog"));
    assert!(blog.extensions.project_servers.contains("docs"));
}

#[tokio::test]
async fn a_skill_is_switched_in_this_project_alone() {
    let skill = |on| PolicyChange::Skill {
        name: "pdf".to_owned(),
        on,
    };
    let above = "[[project]]\npath = \"~/work\"\nskills_off = [\"changelog\"]\n";
    let off = format!("{above}\n[[project]]\npath = \"~/work/shop\"\nskills_off = [\"pdf\"]\n");
    assert_change(above, skill(false), &off).await;
    let on = off.replace("[\"pdf\"]", "[]");
    assert_change(&off, skill(true), &on).await;

    let scratch = Scratch::with(&off);
    let changelog = BTreeSet::from(["changelog".to_owned()]);
    let shop = scratch.read().extensions;
    assert_eq!(
        shop.skills_off,
        ["changelog", "pdf"].map(str::to_owned).into()
    );
    assert_eq!(shop.skills_off_above, changelog);
    let blog = scratch.read_in(&scratch.home().join("work/blog"));
    assert_eq!(blog.extensions.skills_off, changelog);
    let work = scratch.read_in(&scratch.home().join("work")).extensions;
    assert_eq!(work.skills_off, changelog);
    assert_eq!(work.skills_off_above, BTreeSet::new());
}

#[tokio::test]
async fn a_server_that_a_folder_above_has_off_is_named_as_on_in_the_projects_table() {
    let above = format!("{SERVERS}\n[[project]]\npath = \"~/work\"\nmcp_off = [\"docs\"]\n");
    let before = format!("{above}\n[[project]]\npath = \"~/work/shop\"\nmcp_off = [\"docs\"]\n");
    let after =
        format!("{above}\n[[project]]\npath = \"~/work/shop\"\nmcp_off = []\nmcp = [\"docs\"]\n");
    assert_change(&before, server("docs", true), &after).await;
}

#[tokio::test]
async fn another_github_sign_in_takes_the_place_of_the_old_one_and_the_words_on_its_tools_stay() {
    let table = |connection: &str| {
        format!(
            "# mine\n[mcp.github]\ngithub_connection = \"{connection}\" # GitHub\n\
             tools = {{ issue_read = \"read\" }}\n"
        )
    };
    let (old, new) = ("0123456789abcdef0123456789abcdef", "f".repeat(32));
    let change = PolicyChange::GitHubConnection(new.clone());
    assert_change(&table(old), change.clone(), &table(&new)).await;

    // A server of the user's own by that name never turns into Halter's.
    let own = "[mcp.github]\nurl = \"https://mcp.example/\"\n";
    let scratch = Scratch::with(own);
    let shown = scratch.read();
    assert!(scratch.change_shown(&shown, &change).await.is_err());
    assert_eq!(scratch.text(), own);
}

fn new_server(name: &str, place: ServerPlace) -> PolicyChange {
    PolicyChange::NewServer {
        name: name.to_owned(),
        place,
    }
}

/// A program at a made-up place, which gets these credentials and reaches these hosts.
fn tracker(credentials: &[&str], hosts: &[&str]) -> LocalServer {
    let owned = |texts: &[&str]| texts.iter().map(|&text| text.to_owned()).collect();
    LocalServer {
        command: owned(&["/opt/tracker/serve", "--say", "a 'b'"]),
        credentials: owned(credentials),
        hosts: owned(hosts),
        workspace: ServerWorkspace::None,
        read: Vec::new(),
    }
}

#[tokio::test]
async fn a_managed_github_approval_cannot_change_a_replacement_server() {
    let scratch =
        Scratch::with("[mcp.github]\ngithub_connection = \"0123456789abcdef0123456789abcdef\"\n");
    let shown = scratch.read();
    let replacement = "[mcp.github]\nurl = \"https://mcp.example/\"\n";
    fs::write(scratch.file(), replacement).unwrap();
    for change in [server("github", true), tool("issue_read", ToolWord::Read)] {
        let result = scratch.change_shown(&shown, &change).await.unwrap();
        assert!(matches!(result, ChangeOutcome::NotWritten(_)));
        assert_eq!(scratch.text(), replacement);
    }
}

#[tokio::test]
async fn a_new_server_goes_to_the_end_of_the_file_and_is_on_nowhere() {
    let before = "# mine\n[mcp.docs]\nurl = \"https://docs.example/\" # the manual\n";
    let command = "command = [\"/opt/tracker/serve\", \"--say\", \"a 'b'\"]\n";
    let hosted = ServerPlace::Hosted {
        url: "https://mcp.example/v1".parse().unwrap(),
        token: Some("TRACKER_TOKEN".to_owned()),
    };
    for (place, lines) in [
        (
            ServerPlace::Local(tracker(&["TRACKER_KEY"], &["api.example.com"])),
            format!("{command}credentials = [\"TRACKER_KEY\"]\nhosts = [\"api.example.com\"]\n"),
        ),
        (ServerPlace::Local(tracker(&[], &[])), command.to_owned()),
        (
            hosted,
            "url = \"https://mcp.example/v1\"\ntoken = \"TRACKER_TOKEN\"\n".to_owned(),
        ),
    ] {
        let after = format!("{before}\n[mcp.tracker]\n{lines}");
        assert_change(before, new_server("tracker", place.clone()), &after).await;
        let scratch = Scratch::with(&after);
        let extensions = scratch.read().extensions;
        assert_eq!(extensions.project_servers, BTreeSet::new());
        assert_eq!(extensions.servers["tracker"].place, place);
    }
}

#[tokio::test]
async fn a_new_server_takes_the_place_of_no_other_and_never_loses_a_part() {
    let before = "[mcp.tracker]\nurl = \"https://tracker.example\"\n";
    let program = || ServerPlace::Local(tracker(&[], &[]));
    let scratch = Scratch::with(before);
    let outcome = scratch.change(&new_server("tracker", program())).await;
    let error = outcome.unwrap_err();
    assert!(matches!(error, ChangeError::Policy(_)), "{error}");
    assert_eq!(scratch.text(), before);

    let one_line = "mcp = { docs = { url = \"https://docs.example\" } }\n";
    assert_left_alone(&Scratch::with(one_line), &new_server("tracker", program())).await;
    let more = LocalServer {
        workspace: ServerWorkspace::Read,
        ..tracker(&[], &[])
    };
    let change = new_server("tracker", ServerPlace::Local(more));
    assert_left_alone(&Scratch::with("# mine\n"), &change).await;
}

#[tokio::test]
async fn the_tools_of_a_server_that_has_none_are_written_each_off() {
    let change = PolicyChange::ToolsOff {
        server: "docs".to_owned(),
        tools: ["look", "erase"].map(str::to_owned).into(),
    };
    let docs = "[mcp.docs]\nurl = \"https://docs.example\" # the manual\n";
    let tools = "\n[mcp.docs.tools]\nerase = \"off\"\nlook = \"off\"\n";
    let rest = "\n[search]\nenabled = false\n";
    let before = format!("{docs}{rest}");
    assert_change(&before, change.clone(), &format!("{docs}{tools}{rest}")).await;
    let on_one_line = "[mcp]\ndocs = { url = \"https://docs.example\"";
    assert_change(
        &format!("{on_one_line} }}\n"),
        change.clone(),
        &format!("{on_one_line} , tools = {{ erase = \"off\", look = \"off\" }} }}\n"),
    )
    .await;

    // Those that are named keep their word and their place.
    let named = "\n[mcp.docs.tools]\nlook = \"off\" # mine\nread = \"ask\"\n";
    assert_change(
        &format!("{docs}{named}{rest}"),
        change.clone(),
        &format!("{docs}{named}erase = \"off\"\n{rest}"),
    )
    .await;
    let as_names = "[mcp.docs]\nurl = \"https://docs.example\"\ntools = [\"read\"]\n";
    assert_left_alone(&Scratch::with(as_names), &change).await;

    // The user gave one of them a word meanwhile.
    let scratch = Scratch::with(&before);
    let shown = scratch.read();
    let theirs = before.replace("# the manual", "\ntools = { look = \"read\" }");
    fs::write(scratch.file(), &theirs).unwrap();
    let outcome = scratch.change_shown(&shown, &change).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::NotWritten(scratch.read()));
    assert_eq!(scratch.text(), theirs);
}

#[tokio::test]
async fn the_first_change_makes_a_file_only_the_user_can_read() {
    let scratch = Scratch::new();
    let outcome = scratch.change(&PolicyChange::Search(true)).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::Written(scratch.read()));
    assert_eq!(scratch.text(), "[search]\nenabled = true\n");
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&scratch.file()), 0o600);
    assert_eq!(mode(scratch.file().parent().unwrap()), 0o700);
}

#[tokio::test]
async fn nothing_is_written_when_the_file_no_longer_holds_what_was_shown() {
    let scratch = Scratch::with("when_asked = \"ask\"\n");
    let shown = scratch.read();
    let theirs = "when_asked = \"refuse\" # by hand\n";
    fs::write(scratch.file(), theirs).unwrap();
    let change = PolicyChange::WhenAsked(WhenAsked::Wait);
    let outcome = scratch.change_shown(&shown, &change).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::NotWritten(scratch.read()));
    assert_eq!(scratch.text(), theirs);

    // Another setting that changed by hand meanwhile is kept, and does not stand in the way.
    let change = PolicyChange::Checkpoints(false);
    let outcome = scratch.change_shown(&shown, &change).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::Written(scratch.read()));
    assert_eq!(
        scratch.text(),
        format!("{theirs}\n[checkpoints]\nenabled = false\n")
    );
}

#[tokio::test]
async fn a_yes_to_one_reviewer_puts_no_other_in_charge() {
    let scratch = Scratch::with("[review]\nprofile = \"~/strict.toml\"\n");
    let shown = scratch.read();
    let theirs = "[review]\nprofile = \"~/other.toml\"\n";
    fs::write(scratch.file(), theirs).unwrap();
    let review = PolicyChange::WhenAsked(WhenAsked::Review);
    let outcome = scratch.change_shown(&shown, &review).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::NotWritten(scratch.read()));
    assert_eq!(scratch.text(), theirs);

    scratch.change(&review).await.unwrap();
    assert_eq!(scratch.read().when_asked, Some(WhenAsked::Review));
}

#[tokio::test]
async fn a_yes_to_one_advisor_sends_nothing_to_another() {
    let naming = |profile: &str| format!("[advisor]\nprofile = \"{profile}\"\nenabled = false\n");
    let scratch = Scratch::with(&naming("/srv/first.toml"));
    let shown = scratch.read();
    let theirs = naming("/srv/other.toml");
    fs::write(scratch.file(), &theirs).unwrap();
    let on = PolicyChange::Advisor(true);
    let outcome = scratch.change_shown(&shown, &on).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::NotWritten(scratch.read()));
    assert_eq!(scratch.text(), theirs);

    scratch.change(&on).await.unwrap();
    assert!(scratch.read().advisor.unwrap().enabled);
}

#[tokio::test]
async fn an_advisor_is_named_from_the_home_folder_and_never_from_the_workspace() {
    let scratch = Scratch::with("");
    let profile = scratch.home().join(".halter/advisor.toml");
    scratch.change(&named_advisor(&profile)).await.unwrap();
    assert!(
        scratch
            .text()
            .contains("profile = \"~/.halter/advisor.toml\"")
    );
    assert_eq!(scratch.read().advisor.unwrap().profile, profile);

    let before = scratch.text();
    let in_reach = scratch.workspace().join("advisor.toml");
    let refused = scratch.change(&named_advisor(in_reach)).await;
    assert!(
        matches!(refused, Err(ChangeError::Policy(_))),
        "{refused:?}"
    );
    assert_eq!(scratch.text(), before);
}

#[tokio::test]
async fn an_advisor_that_was_named_meanwhile_is_not_replaced() {
    let scratch = Scratch::with("");
    let shown = scratch.read();
    let theirs = "[advisor]\nprofile = \"/srv/theirs.toml\"\nenabled = false\n";
    fs::write(scratch.file(), theirs).unwrap();
    let mine = named_advisor("/srv/mine.toml");
    let outcome = scratch.change_shown(&shown, &mine).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::NotWritten(scratch.read()));
    assert_eq!(scratch.text(), theirs);
}

#[tokio::test]
async fn a_change_a_new_session_would_refuse_is_not_written() {
    let text = "when_asked = \"ask\"\n";
    for change in [
        PolicyChange::CheckpointDays(0),
        PolicyChange::WhenAsked(WhenAsked::Allow),
        PolicyChange::WhenAsked(WhenAsked::Review),
        server("nobody", false),
        server("nobody", true),
    ] {
        let scratch = Scratch::with(text);
        let outcome = scratch.change(&change).await;
        let nothing_to_do = matches!(outcome, Ok(ChangeOutcome::NotWritten(_)));
        assert!(
            nothing_to_do || matches!(outcome, Err(ChangeError::Policy(_))),
            "{change:?}: {outcome:?}"
        );
        assert_eq!(scratch.text(), text);
    }
}

#[tokio::test]
async fn a_change_that_makes_the_file_too_large_to_read_is_not_written() {
    let added = "\n[search]\nenabled = true\n";
    let comment = |length: usize| format!("#{}\n", "x".repeat(length - 2));
    let most = 1024 * 1024 - added.len();

    let text = comment(most + 1);
    let scratch = Scratch::with(&text);
    let outcome = scratch.change(&PolicyChange::Search(true)).await;
    assert!(
        matches!(outcome, Err(ChangeError::Policy(_))),
        "{outcome:?}"
    );
    assert_eq!(scratch.text(), text);

    let scratch = Scratch::with(&comment(most));
    let outcome = scratch.change(&PolicyChange::Search(true)).await.unwrap();
    assert_eq!(outcome, ChangeOutcome::Written(scratch.read()));
    assert_eq!(scratch.text(), comment(most) + added);
}

#[tokio::test]
async fn a_layout_that_would_lose_something_is_left_for_the_user_to_change() {
    let names =
        "[mcp.github]\nurl = \"https://mcp.github.example\"\ntools = [\n  \"get\", # safe\n]\n";
    let words = "[mcp.github]\nurl = \"https://mcp.github.example\"\n\
        tools = {\n  push = \"ask\" # it writes\n}\n";
    let projects = format!("project = [{{ path = \"~/work/shop\", mcp = [\"docs\"] }}]\n{SERVERS}");
    for (text, change) in [
        (names, tool("get", ToolWord::Read)),
        ("sandbox = \"os\"\r\n\n", PolicyChange::Search(true)),
        (&projects, server("docs", false)),
        (words, tool("get", ToolWord::Read)),
    ] {
        assert_left_alone(&Scratch::with(text), &change).await;
    }

    let hook = "{ when = \"before_call\", tools = [\"shell\"], command = [\"/opt/guard.sh\"]";
    for text in [
        format!("project = [{{ path = \"~/work/shop\", hooks = [{hook} }}] }}]\n"),
        format!("hooks = [{hook},\n  timeout_s = 5 # slow\n}}]\n"),
    ] {
        let scratch = Scratch::with(&text);
        assert_left_alone(&scratch, &first_hook(&scratch, false)).await;
    }
}

/// Checks that `change` is one the layout of the file has no place for, and that the file stays.
async fn assert_left_alone(scratch: &Scratch, change: &PolicyChange) {
    let text = scratch.text();
    let outcome = scratch.change(change).await;
    assert!(
        matches!(outcome, Err(ChangeError::Layout { .. })),
        "{outcome:?}"
    );
    assert_eq!(scratch.text(), text);
}

#[tokio::test]
async fn the_file_keeps_its_permissions_and_a_link_to_it_stays_a_link() {
    let scratch = Scratch::with("");
    let kept = scratch.home().join("dotfiles.toml");
    fs::write(&kept, "# mine\n").unwrap();
    fs::set_permissions(&kept, Permissions::from_mode(0o640)).unwrap();
    fs::remove_file(scratch.file()).unwrap();
    symlink("../dotfiles.toml", scratch.file()).unwrap();

    scratch.change(&PolicyChange::Search(true)).await.unwrap();
    assert_eq!(
        fs::read_link(scratch.file()).unwrap(),
        Path::new("../dotfiles.toml")
    );
    assert_eq!(
        fs::read_to_string(&kept).unwrap(),
        "# mine\n\n[search]\nenabled = true\n"
    );
    assert_eq!(
        fs::metadata(&kept).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[tokio::test]
async fn a_read_only_file_is_left_alone() {
    let scratch = Scratch::with("# mine\n");
    fs::set_permissions(scratch.file(), Permissions::from_mode(0o444)).unwrap();
    let outcome = scratch.change(&PolicyChange::Search(true)).await;
    assert!(
        matches!(outcome, Err(ChangeError::NotWritten { .. })),
        "{outcome:?}"
    );
    assert_eq!(scratch.text(), "# mine\n");
}

#[tokio::test]
async fn a_change_waits_two_seconds_for_another_halter_and_then_gives_up() {
    let scratch = Scratch::with("");
    let shown = scratch.read();
    let lock = File::create(scratch.home().join(".halter/policy.lock")).unwrap();
    lock.lock().unwrap();
    let clock = clock();
    let (file, workspace, home) = (scratch.file(), scratch.workspace(), scratch.home());
    let change = PolicyChange::Search(true);
    let changing = change_policy(&file, &workspace, Some(&home), &shown, &change, &clock);
    let waiting = async {
        for _ in 0..100 {
            clock.advance_through_sleep(Duration::from_millis(20)).await;
        }
    };
    let (outcome, ()) = tokio::join!(changing, waiting);
    assert!(matches!(outcome, Err(ChangeError::Busy)), "{outcome:?}");
    assert_eq!(scratch.text(), "");

    lock.unlock().unwrap();
    scratch.change(&change).await.unwrap();
    assert_eq!(scratch.text(), "[search]\nenabled = true\n");
}

fn host(host: &str, allowed: bool) -> PolicyChange {
    PolicyChange::Host {
        host: host.to_owned(),
        allowed,
    }
}

#[tokio::test]
async fn a_host_is_allowed_and_taken_away_in_this_projects_table_alone() {
    let before = "[network]\nallowed_hosts = [\"pypi.org\"]   # everywhere\n\n\
        [[project]]\npath = \"~/work\"\npublic_hosts = [\"docs.example\"]\n";
    let allowed = format!(
        "{before}\n[[project]]\npath = \"~/work/shop\"\npublic_hosts = [\"api.example:8443\"]\n"
    );
    assert_change(before, host("api.example:8443", true), &allowed).await;
    let two = allowed.replace("8443\"]", "8443\", \"cdn.example\"] # both");
    assert_change(
        &allowed.replace("8443\"]", "8443\"] # both"),
        host("cdn.example", true),
        &two,
    )
    .await;
    assert_change(
        &two,
        host("api.example:8443", false),
        &two.replace("\"api.example:8443\", ", ""),
    )
    .await;

    let scratch = Scratch::with(&two);
    let policy = scratch.read();
    assert_eq!(policy.own_public_hosts, ["api.example:8443", "cdn.example"]);
    assert_eq!(policy.hosts_everywhere, ["pypi.org"]);
    assert_eq!(
        policy.reachable_hosts(),
        [
            "pypi.org",
            "docs.example",
            "api.example:8443",
            "cdn.example"
        ]
    );
}

#[tokio::test]
async fn a_host_is_kept_for_a_project_whatever_its_folder_is_called() {
    let scratch = Scratch::with("");
    let folder = scratch
        .home()
        .join("Mon\u{a0}projet \u{202e}a\\\"\n[network]");
    fs::create_dir(&folder).unwrap();
    let outcome = change_policy(
        &scratch.file(),
        &folder,
        Some(&scratch.home()),
        &scratch.read_in(&folder),
        &host("pypi.org", true),
        &clock(),
    )
    .await
    .unwrap();
    assert_eq!(outcome, ChangeOutcome::Written(scratch.read_in(&folder)));
    assert_eq!(scratch.read_in(&folder).own_public_hosts, ["pypi.org"]);
    assert_eq!(scratch.read().own_public_hosts, [""; 0]);
}

#[tokio::test]
async fn a_host_that_no_new_session_could_use_leaves_the_file_as_it_is() {
    let before = "when_asked = \"ask\"\n";
    for bad in ["10.0.0.7", "https://pypi.org", ""] {
        let scratch = Scratch::with(before);
        let outcome = scratch.change(&host(bad, true)).await;
        assert!(outcome.is_err(), "{bad:?}: {outcome:?}");
        assert_eq!(scratch.text(), before);
    }
}

fn names(files: &[&str]) -> Vec<String> {
    files.iter().map(|file| (*file).to_owned()).collect()
}

#[tokio::test]
async fn files_are_hidden_or_left_readable_in_this_projects_table_alone() {
    let hide = |files: &[&str]| PolicyChange::HideFiles {
        files: names(files),
    };
    let leave = |files: &[&str]| PolicyChange::LeaveReadable {
        files: names(files),
    };
    let above = "[[project]]\npath = \"~/work\"\nhidden = [\"notes\"]\n";
    let hidden = format!(
        "{above}\n[[project]]\npath = \"~/work/shop\"\nhidden = [\".env\", \"deploy/a.pem\"]\n"
    );
    assert_change(above, hide(&[".env", "deploy/a.pem"]), &hidden).await;
    // A file that the list has already is not added twice.
    let more = hidden.replace("a.pem\"]", "a.pem\", \".npmrc\"]");
    assert_change(&hidden, hide(&[".env", ".npmrc"]), &more).await;
    let left = format!("{more}left_readable = [\"web/.env\", \"b.key\"]\n");
    assert_change(&more, leave(&["web/.env", "b.key"]), &left).await;

    let shop = |scratch: &Scratch, file: &str| scratch.workspace().join(file);
    let scratch = Scratch::with(&left);
    let policy = scratch.read();
    assert_eq!(
        policy.hidden,
        [
            scratch.home().join("work/notes"),
            shop(&scratch, ".env"),
            shop(&scratch, "deploy/a.pem"),
            shop(&scratch, ".npmrc"),
        ]
    );
    assert_eq!(
        policy.left_readable,
        [shop(&scratch, "web/.env"), shop(&scratch, "b.key")]
    );
    let other = scratch.read_in(&scratch.home().join("work"));
    assert!(other.left_readable.is_empty(), "{other:?}");
}

#[tokio::test]
async fn two_hundred_files_with_any_name_are_hidden_at_once() {
    let scratch = Scratch::with("# mine\n");
    let mut files: Vec<String> = (0..199).map(|at| format!("services/{at}/.env")).collect();
    files.push("a \"quoted\"\n[[project]]\n\u{1b}[2J.pem".to_owned());
    let hide = PolicyChange::HideFiles {
        files: files.clone(),
    };
    scratch.change(&hide).await.unwrap();
    let expected: Vec<_> = files
        .iter()
        .map(|file| scratch.workspace().join(file))
        .collect();
    assert_eq!(scratch.read().hidden, expected);
    assert!(scratch.text().starts_with("# mine\n"));
}

#[tokio::test]
async fn a_file_outside_the_project_can_not_be_named_as_one_of_its_own() {
    for file in ["../.env", "/etc/shadow", ""] {
        let scratch = Scratch::with("");
        let leave = PolicyChange::LeaveReadable {
            files: names(&[file]),
        };
        let outcome = scratch.change(&leave).await;
        assert!(outcome.is_err(), "{file:?}: {outcome:?}");
        assert_eq!(scratch.text(), "");
    }
}
