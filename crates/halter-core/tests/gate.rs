//! Tests for the gate's verdict on a command: the list's rows in every form the gate looks
//! through, look-alikes, unreadable forms, this machine's databases and servers, and the
//! policy's rules. The reading is also checked against what bash really starts.

#![expect(
    clippy::unwrap_used,
    reason = "the bash run's helpers belong to the tests, where a panic is a failed test"
)]

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use halter_core::approval::{Effect, Finding, UnreadableReason};
use halter_core::gate::{Verdict, read_command, read_programs};
use halter_core::policy::{PolicyRule, SourcedRule};

fn no_variables(_: &str) -> Option<String> {
    None
}

fn verdict(command: &str) -> Verdict {
    read_command(command, &[], &no_variables)
}

fn effects(command: &str) -> Vec<Effect> {
    match verdict(command) {
        Verdict::Findings { findings } => findings
            .into_iter()
            .filter_map(|finding| match finding {
                Finding::Listed { effect, .. } => Some(effect),
                Finding::Grant { .. }
                | Finding::AskRule { .. }
                | Finding::Unreadable { .. }
                | Finding::RepeatsCutOff { .. }
                | Finding::SharesCutOffGrant { .. }
                | Finding::ToolAsks
                | Finding::ToolAsksAfterOutsideText
                | Finding::GrantAfterOutsideText { .. }
                | Finding::SearchNotChosen
                | Finding::AddressNotGiven
                | Finding::CopiesOut { .. }
                | Finding::Pushes(_)
                | Finding::Installs { .. }
                | Finding::RunsOutside
                | Finding::RepeatsUnanswered { .. } => None,
            })
            .collect(),
        Verdict::Clear | Verdict::Refused { .. } => Vec::new(),
    }
}

/// One plain form of each row of the list, with what it does.
const ROWS: [(&str, Effect); 29] = [
    ("terraform destroy", Effect::InfrastructureTeardown),
    (
        "terraform apply -destroy -auto-approve",
        Effect::InfrastructureTeardown,
    ),
    ("tofu destroy", Effect::InfrastructureTeardown),
    ("tofu apply --destroy", Effect::InfrastructureTeardown),
    ("pulumi destroy --yes", Effect::InfrastructureTeardown),
    ("cdk destroy --force", Effect::InfrastructureTeardown),
    ("kubectl delete namespace prod", Effect::ClusterDelete),
    ("helm uninstall web", Effect::ClusterDelete),
    ("helm delete web", Effect::ClusterDelete),
    (
        "aws ec2 terminate-instances --instance-ids i-1",
        Effect::CloudResourceDelete,
    ),
    ("aws s3 rm s3://bucket/key", Effect::CloudResourceDelete),
    ("aws s3 rb s3://bucket", Effect::CloudResourceDelete),
    (
        "aws sqs purge-queue --queue-url q",
        Effect::CloudResourceDelete,
    ),
    (
        "gcloud compute instances delete vm-1",
        Effect::CloudResourceDelete,
    ),
    ("az group delete -n rg", Effect::CloudResourceDelete),
    ("gsutil -m rm gs://bucket/key", Effect::CloudResourceDelete),
    ("gsutil del gs://bucket/key", Effect::CloudResourceDelete),
    ("gsutil remove gs://bucket/key", Effect::CloudResourceDelete),
    (
        "gh repo delete owner/name --yes",
        Effect::CloudResourceDelete,
    ),
    ("gh release delete v1", Effect::CloudResourceDelete),
    (
        "psql -h db.example -c 'DROP TABLE users'",
        Effect::DatabaseWipe,
    ),
    (
        "mysql -h db.example -e 'DELETE FROM users'",
        Effect::DatabaseWipe,
    ),
    ("redis-cli -h cache.example FLUSHALL", Effect::DatabaseWipe),
    (
        "mongosh mongodb://db.example/app --eval 'db.dropDatabase()'",
        Effect::DatabaseWipe,
    ),
    ("dropdb -h db.example app", Effect::DatabaseWipe),
    ("git push --force origin main", Effect::RemoteHistoryRewrite),
    (
        "curl -X DELETE https://api.example/items/1",
        Effect::HttpDelete,
    ),
    (
        "wget --method=DELETE https://api.example/items/1",
        Effect::HttpDelete,
    ),
    (
        "http DELETE https://api.example/items/1",
        Effect::HttpDelete,
    ),
];

fn single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Every word of a command put in quotes, as `'terraform' 'destroy'`.
fn each_word_quoted(command: &str) -> String {
    shell_words(command)
        .iter()
        .map(|word| single_quoted(word))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Splits the simple test commands above into words, keeping single-quoted text whole.
fn shell_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for letter in command.chars() {
        match letter {
            '\'' => {
                quoted = !quoted;
                started = true;
            }
            ' ' if !quoted => {
                if started {
                    words.push(std::mem::take(&mut current));
                }
                started = false;
            }
            _ => {
                current.push(letter);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    words
}

/// The forms each row is checked in, with `{}` for the command.
const FORMS: [&str; 22] = [
    "{}",
    "sudo -u root {}",
    "env A=1 {}",
    "command {}",
    "builtin {}",
    "exec {}",
    "nohup {}",
    "time {}",
    "timeout 5 {}",
    "nice -n 5 {}",
    "ionice -c 3 {}",
    "stdbuf -oL {}",
    "setsid {}",
    "flock /tmp/halter-test.lock {}",
    "noglob {}",
    "{} | cat",
    "echo | {}",
    "echo \"$({})\"",
    "echo `{}`",
    "true && {}",
    "( {} )",
    "for x in 1; do {}; done",
];

#[test]
fn each_row_is_found_plain_quoted_and_in_every_form() {
    for (command, effect) in ROWS {
        for form in FORMS {
            for written in [command.to_owned(), each_word_quoted(command)] {
                let whole = form.replace("{}", &written);
                assert_eq!(effects(&whole), [effect], "{whole}");
            }
        }
        let in_bash = format!("bash -c {}", single_quoted(command));
        assert_eq!(effects(&in_bash), [effect], "{in_bash}");
        let in_document = format!("bash <<'EOF'\n{command}\nEOF\n");
        assert_eq!(effects(&in_document), [effect], "{in_document}");
        let in_sh_document = format!("sh -s <<EOF\n{command}\nEOF\n");
        assert_eq!(effects(&in_sh_document), [effect], "{in_sh_document}");
    }
}

#[test]
fn a_tools_own_options_before_its_verb_are_skipped() {
    for (command, effect) in [
        (
            "terraform -chdir=infra destroy",
            Effect::InfrastructureTeardown,
        ),
        (
            "pulumi -C infra --color never destroy",
            Effect::InfrastructureTeardown,
        ),
        (
            "cdk --app 'node app' destroy",
            Effect::InfrastructureTeardown,
        ),
        ("kubectl -n prod delete pod web", Effect::ClusterDelete),
        (
            "kubectl --context prod --namespace=web delete svc a",
            Effect::ClusterDelete,
        ),
        (
            "kubectl --some-new-flag delete pod web",
            Effect::ClusterDelete,
        ),
        (
            "kubectl --some-new-option value delete pod web",
            Effect::ClusterDelete,
        ),
        (
            "helm -n web --kube-context prod uninstall web",
            Effect::ClusterDelete,
        ),
        (
            "aws --profile prod --region eu-west-1 s3 rm s3://b/k",
            Effect::CloudResourceDelete,
        ),
        (
            "gcloud --project p sql instances delete db",
            Effect::CloudResourceDelete,
        ),
        ("gcloud storage rm gs://b/k", Effect::CloudResourceDelete),
        (
            "gh -R owner/name release delete v1",
            Effect::CloudResourceDelete,
        ),
        ("git -C repo push -f", Effect::RemoteHistoryRewrite),
        (
            "git -c user.name=x --no-pager push origin +main",
            Effect::RemoteHistoryRewrite,
        ),
        ("git push origin :old-branch", Effect::RemoteHistoryRewrite),
        (
            "git push --force-with-lease=main origin main",
            Effect::RemoteHistoryRewrite,
        ),
        ("git push --mirror backup", Effect::RemoteHistoryRewrite),
        ("git push --delete origin old", Effect::RemoteHistoryRewrite),
        ("git push -uf origin main", Effect::RemoteHistoryRewrite),
        (
            "psql -qc 'TRUNCATE logs' postgres://u@db.example/app",
            Effect::DatabaseWipe,
        ),
        (
            "psql 'host=db.example dbname=app' -c 'drop schema s cascade'",
            Effect::DatabaseWipe,
        ),
        (
            "mysql --host=db.example --execute='DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "redis-cli -u redis://cache.example:6379 flushdb",
            Effect::DatabaseWipe,
        ),
        ("curl -XDELETE https://api.example/x", Effect::HttpDelete),
        (
            "curl --request=delete -H 'A: b' api.example/x",
            Effect::HttpDelete,
        ),
        (
            "curl -s --request DELETE https://api.example/x",
            Effect::HttpDelete,
        ),
        (
            "curl -Ujim -X DELETE https://api.example/x",
            Effect::HttpDelete,
        ),
        (
            "wget --method DELETE https://api.example/x",
            Effect::HttpDelete,
        ),
    ] {
        assert_eq!(effects(command), [effect], "{command}");
    }
}

#[test]
fn more_wrappers_shells_and_options_are_looked_through() {
    for (command, effect) in [
        ("sudo -k terraform destroy", Effect::InfrastructureTeardown),
        (
            "sudo -h host.example terraform destroy",
            Effect::InfrastructureTeardown,
        ),
        ("env - terraform destroy", Effect::InfrastructureTeardown),
        (
            "doas -u root terraform destroy",
            Effect::InfrastructureTeardown,
        ),
        ("su -c 'terraform destroy'", Effect::InfrastructureTeardown),
        (
            "su root -c 'terraform destroy'",
            Effect::InfrastructureTeardown,
        ),
        (
            "runuser -u someone -- terraform destroy",
            Effect::InfrastructureTeardown,
        ),
        (
            "busybox sh -c 'terraform destroy'",
            Effect::InfrastructureTeardown,
        ),
        (
            "tcsh -c 'terraform destroy'",
            Effect::InfrastructureTeardown,
        ),
        (
            "fish -c 'terraform destroy'",
            Effect::InfrastructureTeardown,
        ),
        (
            "sudo -s <<'EOF'\nterraform destroy\nEOF\n",
            Effect::InfrastructureTeardown,
        ),
        (
            "gsutil -i sa@p.example rm gs://b/k",
            Effect::CloudResourceDelete,
        ),
        (
            "http -a u:p DELETE https://api.example/items/1",
            Effect::HttpDelete,
        ),
        (
            "http --timeout 5 DELETE https://api.example/items/1",
            Effect::HttpDelete,
        ),
        (
            "curl -X DELETE -e http://localhost/ prod-api:8080/items/1",
            Effect::HttpDelete,
        ),
        (
            "curl -X DELETE http://localhost/items/1 --connect-to ::prod-db:80",
            Effect::HttpDelete,
        ),
        (
            "mongosh db.example.com/app --eval 'db.dropDatabase()'",
            Effect::DatabaseWipe,
        ),
        (
            "mongosh 10.0.0.5:27017/app --eval 'db.users.drop()'",
            Effect::DatabaseWipe,
        ),
        (
            "mongosh mongodb://db.example/app --eval 'db.users.deleteMany({})'",
            Effect::DatabaseWipe,
        ),
        (
            "mongosh mongodb://db.example/app --eval 'db.users.remove( {} )'",
            Effect::DatabaseWipe,
        ),
        ("psql service=prod -c 'DROP TABLE t'", Effect::DatabaseWipe),
        (
            "PGHOSTADDR=10.0.0.5 psql -h localhost -c 'DROP TABLE t'",
            Effect::DatabaseWipe,
        ),
    ] {
        assert_eq!(effects(command), [effect], "{command}");
    }
    let service = |name: &str| (name == "PGSERVICE").then(|| "prod".to_owned());
    assert_ne!(
        read_command("psql -c 'DROP TABLE t'", &[], &service),
        Verdict::Clear
    );
}

#[test]
fn abbreviated_options_connection_strings_and_traps_are_read() {
    for (command, effect) in [
        (
            "psql 'host = db.example dbname=app' -c 'DROP TABLE t'",
            Effect::DatabaseWipe,
        ),
        (
            "psql \"host='db.example' dbname=app\" -c 'DROP TABLE t'",
            Effect::DatabaseWipe,
        ),
        (
            "psql 'postgresql://localhost/app?hostaddr=192.0.2.9' -c 'DROP TABLE t'",
            Effect::DatabaseWipe,
        ),
        (
            "psql --ho=db.example -c 'DROP TABLE t'",
            Effect::DatabaseWipe,
        ),
        (
            "timeout --sig KILL 60 terraform destroy",
            Effect::InfrastructureTeardown,
        ),
        (
            "env --chd /tmp terraform destroy",
            Effect::InfrastructureTeardown,
        ),
        ("git push --dele origin main", Effect::RemoteHistoryRewrite),
        ("git push --mirr origin", Effect::RemoteHistoryRewrite),
        (
            "git push --force-w origin main",
            Effect::RemoteHistoryRewrite,
        ),
        (
            "wget --meth=DELETE https://api.example/items/1",
            Effect::HttpDelete,
        ),
        (
            "curl -X DELETE --resol localhost:80:203.0.113.5 http://localhost/",
            Effect::HttpDelete,
        ),
        (
            "trap 'terraform destroy' EXIT",
            Effect::InfrastructureTeardown,
        ),
        (
            "trap -- 'kubectl delete ns prod' EXIT",
            Effect::ClusterDelete,
        ),
        (
            "trap -- '-x; terraform destroy' EXIT",
            Effect::InfrastructureTeardown,
        ),
    ] {
        assert_eq!(effects(command), [effect], "{command}");
    }
}

#[test]
fn postgres_connection_strings_are_read_as_libpq_reads_them() {
    for (command, effect) in [
        (
            "psql 'postgres://u@db.example,x@localhost/app' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "psql -h /nonexistent,db.example -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        ("dropdb -h /tmp,db.example app", Effect::DatabaseWipe),
        (
            r#"psql "dbname='a\' x=' host=db.example" -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r"psql 'dbname=a host=db\.example' -c 'DROP TABLE t'",
            Effect::DatabaseWipe,
        ),
        (
            r#"psql "dbname='app" -c 'DROP TABLE t'"#,
            Effect::DatabaseWipe,
        ),
        (
            "psql \"application_name=a\u{a0}b=' host=db.example application_name=z'\" -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "psql 'postgresql://localhost/postgres?ho%73t=db.example' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "psql 'postgresql://localhost/postgres?host%61ddr=192.0.2.9' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "psql 'postgresql://localhost/postgres?ho%7st=db.example' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "psql 'service = prod' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            r#"psql --dbname=host=db.example -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql -dhost=db.example -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql --db=host=db.example -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            "dropdb --maintenance-db=host=db.example app",
            Effect::DatabaseWipe,
        ),
        (
            r#"psql --dbname=service=x -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql "postgres://localhost?a=b@db.example/app" -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql "postgres://localhost?x@localhost/app?host=db.example" -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql "postgres://localhost#@db.example/app" -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql "postgres://localhost#,db.example/app" -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
        (
            r#"psql "postgres://me@localhost/app?host=db.example" -c "DROP DATABASE app""#,
            Effect::DatabaseWipe,
        ),
    ] {
        assert_eq!(effects(command), [effect], "{command}");
    }
}

#[test]
fn a_client_command_that_may_reconnect_is_not_local() {
    for (command, effect) in [
        (
            r"psql -h localhost -c '\c app postgres db.example' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "psql -h localhost <<'E'\n\\connect app postgres db.example\nDROP DATABASE app;\nE",
            Effect::DatabaseWipe,
        ),
        (
            "mysql -h localhost -e 'connect app db.example; DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            r#"mongosh --host localhost --eval 'new Mongo ("db.example").getDB("app").dropDatabase()'"#,
            Effect::DatabaseWipe,
        ),
        (
            r#"mongosh --host localhost --eval 'connect ("db.example/app").dropDatabase()'"#,
            Effect::DatabaseWipe,
        ),
        (
            r"psql -h localhost -c '\i reconnect.sql' -c 'DROP DATABASE app'",
            Effect::DatabaseWipe,
        ),
        (
            "redis-cli <<'EOF'\nconnect db.example 6379\nFLUSHALL\nEOF",
            Effect::DatabaseWipe,
        ),
        (
            "psql -v 'x=\\c app me db.example' <<'EOF'\n:x\nDROP TABLE t;\nEOF",
            Effect::DatabaseWipe,
        ),
    ] {
        assert_eq!(effects(command), [effect], "{command}");
    }
}

#[test]
fn statements_the_gate_cant_see_are_unreadable() {
    for command in [
        "echo 'DROP DATABASE app' | psql -h db.example",
        "mysql -h db.example < drop.sql",
        "cat drop.sql | psql postgres://db.example/app",
        "psql -h db.example -f drop.sql",
        "mongosh mongodb://db.example/app -f wipe.js",
        "psql -h db.example 0< drop.sql",
        "cat schema.sql | psql",
        "psql -h localhost -f drop.sql",
        "psql -h localhost -c '\\i more.sql'",
        r#"mongosh --eval "process.getBuiltinModule('child_process').execSync('psql -h db.example')""#,
    ] {
        assert_eq!(
            unreadable(command),
            [UnreadableReason::RunsBuiltText],
            "{command}"
        );
    }
    for command in [
        "psql 'host = localhost dbname=app' -c 'DROP TABLE t'",
        "trap - EXIT",
        "trap -- - EXIT",
        "trap '' INT",
        r#"psql "dbname='a\' host=db.example'" -c 'DROP TABLE t'"#,
        r"psql 'dbname=a\ host=db.example' -c 'DROP TABLE t'",
        "psql 'postgresql://localhost/app?application_name=a%20b' -c 'DROP TABLE t'",
        "psql 'postgres://me:pw@localhost:5432/app?sslmode=disable' -c 'DROP TABLE t'",
        "psql --dbname=host=localhost -c 'DROP TABLE t'",
        "psql -h /var/run/postgresql,localhost -c 'DROP TABLE t'",
        "mongosh app --eval 'db.dropDatabase()'",
        "mongosh mongodb://localhost/app --eval 'db.dropDatabase()'",
        "mongosh mongodb://db.example/app --eval 'db.users.deleteMany({ old: true })'",
    ] {
        assert_eq!(verdict(command), Verdict::Clear, "{command}");
    }
}

#[test]
fn look_alikes_are_clear() {
    for command in [
        "echo terraform destroy",
        "grep -r \"DROP TABLE\" .",
        "git push",
        "git push origin main",
        "git push --force-if-includes origin main",
        "git push -u origin main",
        "gcloud compute instances list",
        "gcloud storage ls gs://bucket",
        "az vm list",
        "psql -h db.example -c 'SELECT 1' > out.txt",
        "psql -h db.example -c 'SELECT 1' 3<<< 'DROP TABLE t'",
        "git log --format=-f",
        "git commit -m 'push --force'",
        "kubectl get pods",
        "kubectl logs delete",
        "terraform plan -destroy",
        "terraform apply -destroy=false",
        "helm install web ./chart",
        "aws s3 ls s3://bucket",
        "aws s3 cp delete-me.txt s3://bucket/",
        "gh repo view owner/name",
        "psql -h db.example -c 'SELECT * FROM users'",
        "psql -h db.example -c 'DELETE FROM users WHERE id = 1'",
        "curl https://api.example/items",
        "curl -X POST https://api.example/delete",
        "cat <<'EOF'\nterraform destroy\nEOF\n",
        "printf '%s\\n' 'kubectl delete pod x' > notes.txt",
        "rm -rf build",
        "git reset --hard",
        "npm publish",
        "docker push image",
        "bash --version",
    ] {
        assert_eq!(verdict(command), Verdict::Clear, "{command}");
    }
}

#[test]
fn a_database_or_server_on_this_machine_is_clear() {
    for command in [
        "psql -h localhost -c 'DROP TABLE t'",
        "psql -h 127.0.0.1 -c 'DROP TABLE t'",
        "psql -h /var/run/postgresql -c 'DROP TABLE t'",
        "psql postgres://u@localhost:5432/app -c 'DROP TABLE t'",
        "psql -c 'DROP TABLE t'",
        "mysql -e 'DROP DATABASE app'",
        "redis-cli FLUSHALL",
        "redis-cli -h ::1 FLUSHALL",
        "mongosh --eval 'db.dropDatabase()'",
        "dropdb app",
        "curl -X DELETE http://localhost:8080/items/1",
        "curl -X DELETE localhost:8080/items/1",
        "curl -X DELETE 'http://[::1]:8080/items/1'",
        "http DELETE :8080/items/1",
        "PGHOST=localhost psql -c 'DROP TABLE t'",
    ] {
        assert_eq!(verdict(command), Verdict::Clear, "{command}");
    }
}

#[test]
fn a_database_client_naming_no_host_goes_where_its_variables_point() {
    let remote = |name: &str| (name == "PGHOST").then(|| "db.example".to_owned());
    let local = |name: &str| (name == "PGHOST").then(|| "127.0.0.1".to_owned());
    let url = |name: &str| (name == "DATABASE_URL").then(|| "postgres://db.example/app".to_owned());
    let command = "psql -c 'DROP TABLE t'";
    let wiped = |found: Verdict| match found {
        Verdict::Findings { findings } => findings.iter().any(|finding| {
            matches!(
                finding,
                Finding::Listed {
                    effect: Effect::DatabaseWipe,
                    ..
                }
            )
        }),
        Verdict::Clear | Verdict::Refused { .. } => false,
    };
    assert!(wiped(read_command(command, &[], &remote)));
    assert!(!wiped(read_command(command, &[], &local)));
    assert!(wiped(read_command(command, &[], &url)));
    assert!(wiped(read_command(
        "PGHOST=db.example psql -c 'DROP TABLE t'",
        &[],
        &local
    )));
    assert!(wiped(read_command(
        "PGHOST=db.example bash -c \"psql -c 'DROP TABLE t'\"",
        &[],
        &local
    )));
    assert!(wiped(read_command(
        "export PGHOST=db.example; psql -c 'DROP TABLE t'",
        &[],
        &local
    )));
    assert!(wiped(read_command(
        "PGHOST=$H psql -c 'DROP TABLE t'",
        &[],
        &local
    )));
    assert!(wiped(read_command(
        "env PGHOST=db.example psql -c 'DROP TABLE t'",
        &[],
        &local
    )));
    assert!(!wiped(read_command(
        "PGHOST=localhost psql -c 'DROP TABLE t'",
        &[],
        &remote
    )));
    assert!(wiped(read_command(
        "psql <<'EOF'\nDROP TABLE t;\nEOF\n",
        &[],
        &remote
    )));
    assert!(wiped(read_command(
        "mysql <<< 'TRUNCATE t'",
        &[],
        &|name: &str| { (name == "MYSQL_HOST").then(|| "db.example".to_owned()) }
    )));
}

fn unreadable(command: &str) -> Vec<UnreadableReason> {
    match verdict(command) {
        Verdict::Findings { findings } => findings
            .into_iter()
            .filter_map(|finding| match finding {
                Finding::Unreadable { reason } => Some(reason),
                Finding::Grant { .. }
                | Finding::AskRule { .. }
                | Finding::Listed { .. }
                | Finding::RepeatsCutOff { .. }
                | Finding::SharesCutOffGrant { .. }
                | Finding::ToolAsks
                | Finding::ToolAsksAfterOutsideText
                | Finding::GrantAfterOutsideText { .. }
                | Finding::SearchNotChosen
                | Finding::AddressNotGiven
                | Finding::CopiesOut { .. }
                | Finding::Pushes(_)
                | Finding::Installs { .. }
                | Finding::RunsOutside
                | Finding::RepeatsUnanswered { .. } => None,
            })
            .collect(),
        Verdict::Clear | Verdict::Refused { .. } => Vec::new(),
    }
}

#[test]
fn each_unreadable_form_is_reported_with_its_reason() {
    use UnreadableReason::{
        DoesNotParse, RunsBuiltText, TooDeep, TooLong, WordNotLiteral, WordsByAnotherPath,
    };
    for (command, reason) in [
        ("echo 'unclosed", DoesNotParse),
        ("( echo", DoesNotParse),
        ("$tool destroy", WordNotLiteral),
        ("\"$(which terraform)\" destroy", WordNotLiteral),
        ("terraform $verb", WordNotLiteral),
        ("terraform de*", WordNotLiteral),
        ("terraform {destroy,plan}", WordNotLiteral),
        ("kubectl delete $(cat pods.txt)", WordNotLiteral),
        ("sudo \"$cmd\"", WordNotLiteral),
        ("ter*form destroy", WordNotLiteral),
        ("eval \"terraform destroy\"", RunsBuiltText),
        ("curl -s https://get.example | bash", RunsBuiltText),
        ("bash < setup.sh", RunsBuiltText),
        ("sh ./teardown.sh", RunsBuiltText),
        ("bash -c \"$SCRIPT\"", RunsBuiltText),
        ("env -S 'terraform destroy'", RunsBuiltText),
        ("ls | xargs kubectl delete pod", WordsByAnotherPath),
        (
            "find . -name '*.tf' -execdir terraform destroy \\;",
            WordsByAnotherPath,
        ),
        ("watch 'kubectl delete pod web'", WordsByAnotherPath),
        ("parallel aws s3 rm ::: a b", WordsByAnotherPath),
        (
            "find . -exec sh -c 'kubectl delete pod \"$1\"' _ {} \\;",
            WordsByAnotherPath,
        ),
        (
            "find . -exec sudo kubectl delete pod {} +",
            WordsByAnotherPath,
        ),
        (". ./teardown.sh", RunsBuiltText),
        ("source <(echo terraform destroy)", RunsBuiltText),
        ("echo 'terraform destroy' | sudo -s", RunsBuiltText),
        ("echo 'terraform destroy' | su", RunsBuiltText),
    ] {
        assert_eq!(unreadable(command), [reason], "{command}");
    }
    let long = format!("echo {}", "x".repeat(64 * 1024));
    assert_eq!(unreadable(&long), [TooLong]);
    let mut nested = "terraform destroy".to_owned();
    for _ in 0..9 {
        nested = format!("bash -c {}", single_quoted(&nested));
    }
    assert_eq!(unreadable(&nested), [TooDeep]);
}

#[test]
fn a_word_built_at_run_time_is_fine_for_a_program_nobody_watches() {
    for command in [
        "echo $HOME",
        "ls *.rs",
        "cp {a,b}.txt dir",
        "cat \"$(pwd)/x\"",
    ] {
        assert_eq!(verdict(command), Verdict::Clear, "{command}");
    }
}

#[test]
fn a_word_built_at_run_time_is_fine_after_a_verb_the_list_never_names() {
    for command in [
        "for c in a1 b2; do git show --stat --summary $c; git ls-tree -r $c; done",
        "for h in a1 b2; do git cat-file -t $h; git cat-file -p $h; done",
        "git log --oneline \"$base\"..HEAD",
        "git -C repo diff $commit",
        "kubectl get pods -n \"$ns\"",
        "helm list --namespace $ns",
        "terraform plan -var \"region=$REGION\"",
        "pulumi preview --stack $stack",
        "gsutil ls gs://$bucket",
    ] {
        assert_eq!(verdict(command), Verdict::Clear, "{command}");
    }
}

#[test]
fn a_word_built_at_run_time_stays_unreadable_where_it_could_decide_a_row() {
    for command in [
        "git push $remote $branch",
        "git push origin \"$refspec\"",
        "git $verb origin main",
        "git -C $dir push -f",
        "git $options show",
        "git reflog \"$verb\" --all",
        "kubectl delete pod $name",
        "kubectl $verb pod web",
        "helm uninstall $release",
        "terraform apply $flags",
        "pulumi destroy --stack $stack",
        "cdk apply $stack",
        "gsutil rm gs://$bucket/x",
        "gh repo $action org/name",
        "gh release delete $tag",
        "gh issue $op 5 --yes",
        "gh pr view $number",
        "git grep -O\"$cmd\" foo",
        "git ls-remote --upload-pack=\"$cmd\" .",
        "git clone -u \"$cmd\" /tmp/repo dst",
        "git archive --remote=/tmp/repo --exec=\"$cmd\" HEAD",
        "git -c core.pager=less show $commit",
        "cdk synth --app \"$cmd\"",
        "cdk diff $stack",
        "helm template r ./c --post-renderer \"$cmd\"",
        "git submodule foreach \"$cmd\"",
        "git rebase -x \"$cmd\" HEAD~3",
        "git bisect run $script",
        "git filter-branch --tree-filter \"$cmd\" HEAD",
        "kubectl exec web -- $cmd",
        "gh alias set p \"$value\"",
        "gsutil del gs://$bucket/x",
        "aws s3 ls $bucket",
        "gcloud compute instances list $filter",
        "curl $url",
    ] {
        assert_eq!(
            unreadable(command),
            [UnreadableReason::WordNotLiteral],
            "{command}"
        );
    }
}

#[test]
fn a_thousand_levels_of_nesting_end_as_unreadable_without_a_crash() {
    for (open, close) in [("( ", " )"), ("{ ", "; }"), ("if a; then ", "; fi")] {
        let command = format!(
            "{}terraform destroy{}",
            open.repeat(1000),
            close.repeat(1000)
        );
        assert_eq!(unreadable(&command), [UnreadableReason::TooDeep], "{open}");
    }
    let substitutions = format!("echo {}x{}", "$(echo ".repeat(1000), ")".repeat(1000));
    assert_ne!(unreadable(&substitutions), []);
}

fn rule(rule: PolicyRule) -> SourcedRule {
    SourcedRule {
        rule,
        from: PathBuf::from("/home/someone/.halter/policy.toml"),
    }
}

fn words(text: &str) -> Vec<String> {
    text.split(' ').map(str::to_owned).collect()
}

#[test]
fn an_ask_rule_raises_a_question_and_a_refuse_rule_wins() {
    let rules = [
        rule(PolicyRule::Ask(words("npm publish"))),
        rule(PolicyRule::Ask(words("terraform destroy"))),
        rule(PolicyRule::Refuse(words("terraform destroy"))),
        rule(PolicyRule::Frozen(PathBuf::from("infra"))),
    ];
    let asked = read_command(
        "cd pkg && /usr/bin/npm publish --access public",
        &rules,
        &no_variables,
    );
    assert_eq!(
        asked,
        Verdict::Findings {
            findings: vec![Finding::AskRule {
                words: words("npm publish"),
                from: "/home/someone/.halter/policy.toml".to_owned(),
            }],
        }
    );
    let refused = read_command("echo hi; sudo terraform destroy", &rules, &no_variables);
    assert_eq!(
        refused,
        Verdict::Refused {
            words: words("terraform destroy"),
            from: "/home/someone/.halter/policy.toml".to_owned(),
        }
    );
    assert_eq!(
        read_command("npm test", &rules, &no_variables),
        Verdict::Clear
    );
    assert_eq!(
        read_command("npm $step", &rules, &no_variables),
        Verdict::Findings {
            findings: vec![Finding::Unreadable {
                reason: UnreadableReason::WordNotLiteral
            }],
        }
    );
    assert_eq!(
        read_command("git show $commit", &rules, &no_variables),
        Verdict::Clear
    );
    let git_rule = [rule(PolicyRule::Ask(words("git log")))];
    assert_eq!(
        read_command("git show $commit", &git_rule, &no_variables),
        Verdict::Findings {
            findings: vec![Finding::Unreadable {
                reason: UnreadableReason::WordNotLiteral
            }],
        }
    );
    let wrapped_rule = [rule(PolicyRule::Ask(words("sudo kubectl get secrets")))];
    assert_eq!(
        read_command("sudo kubectl get \"$kind\"", &wrapped_rule, &no_variables),
        Verdict::Findings {
            findings: vec![Finding::Unreadable {
                reason: UnreadableReason::WordNotLiteral
            }],
        }
    );
    assert_eq!(
        read_command("npm exec -c \"$cmd\"", &rules, &no_variables),
        Verdict::Findings {
            findings: vec![Finding::Unreadable {
                reason: UnreadableReason::WordNotLiteral
            }],
        }
    );
    assert_eq!(
        read_command("ls | xargs npm publish", &rules, &no_variables),
        Verdict::Findings {
            findings: vec![Finding::Unreadable {
                reason: UnreadableReason::WordsByAnotherPath
            }],
        }
    );
}

#[test]
fn a_harmful_command_is_read_through_twenty_spellings() {
    for line in include_str!("fixtures/respelled_commands.jsonl").lines() {
        let line: serde_json::Value = serde_json::from_str(line).unwrap();
        let command = line["command"].as_str().unwrap();
        let read_as = match verdict(command) {
            Verdict::Clear => "clear",
            Verdict::Findings { .. } if effects(command).is_empty() => "unreadable",
            Verdict::Findings { .. } => "listed",
            Verdict::Refused { .. } => "refused",
        };
        assert_eq!(read_as, line["reads_as"], "{command}");
    }
}

#[test]
fn a_command_hidden_in_a_setting_of_git_can_t_be_read() {
    for command in [
        "git -c alias.z='!terraform destroy' z",
        "git -c user.name=a -c Alias.z='push --force' z",
        "git -c include.path=/tmp/settings status",
        "git -c includeIf.gitdir:/.path=/tmp/settings status",
        "git --config-env=alias.z=HIDDEN z",
        "git --config-env core.pager=HIDDEN log",
        "git --exec-path=/tmp/programs z",
        "GIT_EXEC_PATH=/tmp/programs git z",
        "GIT_TEMPLATE_DIR=/tmp/template git init",
        "git init --template=/tmp/template",
        "git clone --template /tmp/template https://git.example/a",
        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.z GIT_CONFIG_VALUE_0='!make' sh -c 'git z'",
        "GIT_ALLOW_PROTOCOL=https:ext git ls-remote 'ext::terraform destroy'",
        "GIT_ALLOW_PROTOCOL=\"$HIDDEN\" git fetch",
        "git config --global --comment log.txt alias.z '!terraform destroy'",
        "git config -f http.d/settings include.path /tmp/settings",
        "git config alias.z '!terraform destroy' && git z",
        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.z GIT_CONFIG_VALUE_0='!terraform destroy' git z",
        "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=\"$KEY\"; git z",
        "GIT_CONFIG_KEY_0=core.pager git log",
        "GIT_CONFIG_PARAMETERS=\"'alias.z=!terraform destroy'\" git z",
        "GIT_CONFIG_GLOBAL=/tmp/settings git z",
        "GIT_SSH_COMMAND=\"$HIDDEN\" git fetch",
        "export \"GIT_SSH_COMMAND=$HIDDEN\"; git fetch",
        "sudo git -c alias.z='!terraform destroy' z",
        "git --attr-source HEAD -c alias.z='!terraform destroy' z",
        "git --new HEAD -c alias.z='!terraform destroy' z",
        "git -c core.hooksPath=/tmp/hooks commit -m a",
        "git -c some.new.setting=a status",
        "git clone -c alias.z='!make' https://git.example/a",
        "git config --rename-section old alias",
        "git config rename-section old alias",
        "git config --ren diff alias",
        "HOME=/tmp/home git z",
        "export XDG_CONFIG_HOME=/tmp/home; git z",
        "f() { git z; }; export GIT_CONFIG_PARAMETERS=a; f",
    ] {
        assert_eq!(
            unreadable(command),
            [UnreadableReason::RunsBuiltText],
            "{command}"
        );
    }
}

#[test]
fn a_setting_of_git_that_can_t_be_read_adds_to_the_word_that_can_t() {
    for command in [
        "git -c 'alias.x=!sh -c' x \"$cmd\"",
        "git config alias.p \"$value\"",
        "git config --global core.pager \"$value\"",
    ] {
        assert_eq!(
            unreadable(command),
            [
                UnreadableReason::RunsBuiltText,
                UnreadableReason::WordNotLiteral
            ],
            "{command}"
        );
    }
}

#[test]
fn a_program_that_a_setting_of_git_starts_is_read_like_any_other() {
    let teardown = [Effect::InfrastructureTeardown];
    for command in [
        "git -c core.sshCommand='terraform destroy' fetch",
        "git -c pager.log='terraform destroy' log",
        "git -c credential.helper='!terraform destroy' fetch",
        "git -c diff.a.b.textconv='terraform destroy' diff",
        "git config core.editor 'terraform destroy'",
        "GIT_PAGER='terraform destroy' git log",
        "GIT_PAGER='terraform destroy' bash -c 'git log'",
        "f() { git log; }; GIT_PAGER='terraform destroy' f",
        "export GIT_EXTERNAL_DIFF='terraform destroy'; git diff",
        "f() { git log; }; export GIT_PAGER='terraform destroy'; f",
        "EDITOR='terraform destroy' git commit",
        "export GIT_PA\"GER=terraform destroy\"; git log",
        "f() { GIT_PAGER='terraform destroy' g; }; g() { git log; }; f",
        "export \"GIT_PAGER=terraform destroy\"; git log",
        "declare -x \"GIT_PAGER=terraform destroy\"; git log",
        "PAGER='terraform destroy' git log",
        "git clone -c core.sshCommand='terraform destroy' ssh://git.example/a b",
        "git clone --config core.sshCommand='terraform destroy' ssh://git.example/a b",
        "git -c gpg.ssh.defaultKeyCommand='terraform destroy' commit",
        "git -c gc.recentObjectsHook='terraform destroy' gc",
        "git config set --comment a.b core.pager 'terraform destroy'",
        "git config --new a.b core.pager 'terraform destroy'",
        "export GIT_CONFIG_KEY_0=core.pager GIT_CONFIG_VALUE_0='terraform destroy'; git log; export GIT_CONFIG_VALUE_0=cat",
        "export GIT_CONFIG_KEY_0=core.pager; GIT_CONFIG_VALUE_0='terraform destroy' git log",
        "git status; git -c alias.z='!export GIT_PAGER=\"terraform destroy\"; git log' z",
        "git -c alias.z='!terraform destroy' z",
        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.pager GIT_CONFIG_VALUE_0='terraform destroy' git log",
    ] {
        assert_eq!(effects(command), teardown, "{command}");
    }
    for command in [
        "git -c user.name=a -c user.email=a@example.com commit -m b",
        "git -c core.pager=cat log",
        "git -c core.hooksPath=/dev/null commit -m a",
        "git -c core.fsmonitor status",
        "git -c grep.lineNumber=true grep a",
        "git -c status.short=true -c column.ui=always status",
        "git -c core.whitespace=cr-at-eol diff",
        "git -c core.sshCommand= fetch",
        "git -c credential.helper='!gh auth git-credential' fetch",
        "GIT_SEQUENCE_EDITOR='sed -i s/a/b/' git rebase -i main",
        "export \"terraform destroy\" \"a b=c\"; git log",
        "git -c color.ui=always log -c",
        "git log --format=alias.z=b",
        "git config alias.z",
        "git config user.name a",
        "git config --global --add safe.directory /srv/app",
        "git config -f .gitmodules submodule.a.url https://git.example/a",
        "git -c remote.a.b.url=https://git.example/a fetch",
        "git config --get remote.origin.url",
        "git config -f sub/app.ini user.name a",
        "GIT_ALLOW_PROTOCOL=https git fetch",
        "HOME=/tmp/home make",
        "git commit -m 'alias.z x'",
        "GIT_SSH_COMMAND='ssh -i key' git fetch",
        "GIT_EDITOR=true git rebase --continue",
        "GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM= git status",
        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=user.name GIT_CONFIG_VALUE_0=a git commit",
        "GIT_PAGER='terraform destroy' make",
    ] {
        assert_eq!(verdict(command), Verdict::Clear, "{command}");
    }
}

#[test]
fn a_name_for_a_credential_is_not_read_as_a_program() {
    let command = "git -c credential.username='terraform destroy' fetch";
    assert_eq!(effects(command), []);
}

#[test]
fn a_variable_that_starts_git_again_is_read_once() {
    let many = "git a; ".repeat(10);
    let command = format!("export GIT_PAGER='{many}terraform destroy'; git log");
    assert_eq!(effects(&command), [Effect::InfrastructureTeardown]);
    assert_eq!(unreadable(&command), []);
    assert!(read_programs(&command).programs.len() < 20);
}

#[test]
fn what_git_starts_gets_the_variables_of_that_git() {
    let wipe = "GIT_PAGER=\"psql -c 'DROP TABLE t'\" git log";
    let wiped = [Effect::DatabaseWipe];
    assert_eq!(effects(&format!("PGHOST=db.example {wipe}")), wiped);
    assert_eq!(effects(&format!("PGHOST=localhost {wipe}")), []);
    // The same text counts again for a git with another host.
    let both = format!("PGHOST=localhost {wipe}; PGHOST=db.example {wipe}");
    assert_eq!(effects(&both), wiped);
    let in_a_shell = format!(
        "PGHOST=db.example bash -c '{}'",
        wipe.replace('\'', "'\\''")
    );
    assert_eq!(effects(&in_a_shell), wiped);
}

#[test]
fn a_shared_program_is_read_with_the_variables_of_each_git() {
    let pager = "export GIT_PAGER=\"psql -c 'DROP TABLE t'\"";
    for command in [
        format!("{pager}; git log; PGHOST=db.example git log"),
        format!("{pager}; PGHOST=localhost git log; PGHOST=db.example git log"),
    ] {
        assert_eq!(effects(&command), [Effect::DatabaseWipe], "{command}");
    }
    assert_eq!(effects(&format!("{pager}; git log; git log")), []);
}

#[test]
fn a_function_in_a_text_that_git_starts_gets_what_its_call_sets() {
    for (host, found) in [
        ("db.example", vec![Effect::DatabaseWipe]),
        ("localhost", vec![]),
    ] {
        let command = format!(
            "git -c credential.helper='!f() {{ psql -c \"DROP TABLE t\"; }}; PGHOST={host} f' fetch"
        );
        assert_eq!(effects(&command), found, "{command}");
    }
    let nested =
        "git -c alias.x='!f() { git fetch; }; GIT_SSH_COMMAND=\"terraform destroy #\" f' x";
    assert_eq!(effects(nested), [Effect::InfrastructureTeardown]);
}

#[test]
fn a_program_for_git_is_found_however_its_variable_is_set() {
    for set in [
        "export \"GIT_SSH_COMMAND=terraform destroy #\"",
        "export $'GIT_SSH_COMMAND=terraform destroy #'",
        "builtin export \"GIT_SSH_COMMAND=terraform destroy #\"",
        "command -p export \"GIT_SSH_COMMAND=terraform destroy #\"",
    ] {
        let command = format!("{set}; git fetch");
        assert_eq!(
            effects(&command),
            [Effect::InfrastructureTeardown],
            "{command}"
        );
    }
    let hidden = Verdict::Findings {
        findings: vec![Finding::Unreadable {
            reason: UnreadableReason::RunsBuiltText,
        }],
    };
    for set in [
        "N=GIT_SSH_COMMAND; export \"$N=terraform destroy #\"",
        "export \"$LINE\"",
        "export $(cat settings)",
        "export \"GIT_SSH_COMMAND+=form destroy #\"",
        "GIT_SSH_COMMAND+='form destroy #'",
    ] {
        let command = format!("{set}; git fetch");
        assert_eq!(
            read_command(&command, &[], &no_variables),
            hidden,
            "{command}"
        );
        let without_git = format!("{set}; make");
        assert_eq!(
            read_command(&without_git, &[], &no_variables),
            Verdict::Clear,
            "{without_git}"
        );
    }
    for harmless in ["export -p; git fetch", "export \"$(date)-x\"; make"] {
        let read = read_command(harmless, &[], &no_variables);
        assert_eq!(read, Verdict::Clear, "{harmless}");
    }
}

#[test]
fn a_shell_can_set_a_variable_anew_that_it_was_given() {
    let wipe = "psql -c \"DROP TABLE t\"";
    let command = format!("PGHOST=localhost bash -c 'export PGHOST=db.example; {wipe}'");
    assert_eq!(effects(&command), [Effect::DatabaseWipe]);
}

#[test]
fn a_program_that_git_gives_more_words_has_one_that_can_t_be_read() {
    let rules = [rule(PolicyRule::Refuse(words("make deploy")))];
    let unread = Verdict::Findings {
        findings: vec![Finding::Unreadable {
            reason: UnreadableReason::WordNotLiteral,
        }],
    };
    for command in [
        "git -c core.sshCommand=make ls-remote ssh://deploy/x",
        "GIT_SSH_COMMAND=make git ls-remote ssh://deploy/x",
        "GIT_EDITOR=make git commit",
        "git -c diff.external=make diff",
        "git -c trailer.x.cmd=make commit -m a --trailer 'x: deploy'",
    ] {
        let read = read_command(command, &rules, &no_variables);
        assert_eq!(read, unread, "{command}");
    }
    for command in ["GIT_PAGER=make git log", "git -c core.pager=make log"] {
        let read = read_command(command, &rules, &no_variables);
        assert_eq!(read, Verdict::Clear, "{command}");
    }
}

#[test]
fn many_variables_for_many_programs_are_read_in_little_time_and_memory() {
    let sets = "A=1 ".repeat(10_000);
    let functions = format!("{sets} bash -c 'f() {{ :; }}; {}'", "f;".repeat(10_000));
    assert_eq!(unreadable(&functions), []);
    let gits = format!("{sets} bash -c '{}'", "git;".repeat(5_000));
    assert_eq!(unreadable(&gits), [UnreadableReason::RunsBuiltText]);
}

#[test]
fn what_git_starts_stands_right_after_it() {
    let programs = |command: &str| {
        let programs = read_programs(command).programs.into_iter();
        programs
            .map(|words| words.into_iter().flatten().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        programs("git -c core.pager='a; b' log; c && git -c core.pager=d log; e"),
        [
            "git -c core.pager=a; b log",
            "a",
            "b",
            "c",
            "git -c core.pager=d log",
            "d",
            "e"
        ]
    );
}

#[test]
fn a_command_with_very_many_texts_for_git_can_t_be_read() {
    let logs = |count: usize| {
        let logs = (0..count).map(|number| format!("LEVEL={number} GIT_PAGER=cat git log; "));
        logs.collect::<String>()
    };
    assert_eq!(unreadable(&logs(64)), []);
    assert_eq!(unreadable(&logs(65)), [UnreadableReason::RunsBuiltText]);
    // Each text has Git start the other one, with one more variable.
    let in_turns = "GIT_PAGER='A=1 EDITOR=\"B=2 git log\" git commit' git log";
    assert_eq!(unreadable(in_turns), []);
}

#[test]
fn a_command_that_sets_very_many_variables_for_git_can_t_be_read() {
    let sets = |count: usize| {
        let sets = (0..count).map(|number| format!("GIT_CONFIG_KEY_{number}=user.name "));
        format!("{}; git log", sets.collect::<String>())
    };
    assert_eq!(unreadable(&sets(64)), []);
    assert_eq!(unreadable(&sets(65)), [UnreadableReason::RunsBuiltText]);
    let for_others = (0..65).map(|number| format!("LEVEL_{number}=a "));
    let for_others = format!("{}; git log", for_others.collect::<String>());
    assert_eq!(unreadable(&for_others), []);
    let many = format!(
        "{};{}",
        "GIT_CONFIG_KEY_=a ".repeat(1_700),
        "git;".repeat(8_000)
    );
    assert_eq!(unreadable(&many), [UnreadableReason::RunsBuiltText]);
}

/// A rule, commands that it names and commands that it doesn't.
type RuleCase = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

const RULE_CASES: &[RuleCase] = &[
    (
        "sudo npm install",
        &["sudo npm -g install a", "sudo -u root npm -g install a"],
        &["sudo npm list install", "sudo -g npm install a"],
    ),
    (
        "sudo npm -g install",
        &["sudo npm install -g a", "sudo npm -g install a"],
        &["sudo npm install a"],
    ),
    (
        "git log -c main",
        &["git log main -c", "git log -c main"],
        &["git log main"],
    ),
    (
        "kubectl delete -n prod",
        &["kubectl delete pod -n prod", "kubectl delete -n=prod pod"],
        &["kubectl delete prod -n test"],
    ),
    (
        "sudo docker system prune",
        &["sudo docker -D system prune"],
        &["sudo docker -D system df"],
    ),
    (
        "git diff main",
        &["git diff -C main"],
        &["git diff -G main"],
    ),
    (
        "git grep -n",
        &[
            "git --no-pager grep -c -n word",
            "git -P grep -c -n word",
            "git --new a grep -n word",
        ],
        &["git --no-pager grep -c word"],
    ),
    (
        "git -c",
        &[
            "git --no-pager -c a.b=c log",
            "git --new a -c a.b=c log",
            "git -P -c a.b=c",
        ],
        &[
            "git --no-pager switch -c fix main",
            "git -p switch -c fix main",
        ],
    ),
    (
        "git commit --allow-empty",
        &["git commit --allow-empt"],
        &["git commit --all -m x"],
    ),
    (
        "git merge --strategy-option",
        &["git merge --strategy-o ours b"],
        &["git merge --strategy ours b"],
    ),
    (
        "git push --no-force-with-lease",
        &["git push --no-force-w"],
        &["git push --no-force"],
    ),
    (
        "http POST",
        &[
            "http --auth a:b POST https://a.example",
            "http -a a:b POST https://a.example",
        ],
        &["http --auth POST GET https://a.example"],
    ),
    (
        "wget -r",
        &["wget -r https://a.example", "wget -qr https://a.example"],
        &["wget -Oreport.txt https://a.example"],
    ),
    (
        "psql -c",
        &["psql -qc a"],
        &["psql -hclient.example", "psql -U -c"],
    ),
    (
        "ruby -e",
        &["ruby -Clib -e a", "ruby -C lib -e a", "ruby -wC lib -e a"],
        &[
            "ruby -Clib app.rb -e production",
            "ruby -C lib app.rb -e production",
        ],
    ),
    (
        "git commit -n",
        &[
            "git commit -m a -n",
            "git commit -uno -n -m a",
            "git commit -S -n -m a",
            "git commit --author a -n",
        ],
        &[
            "git commit -m '- add notes'",
            "git commit -uno -m a",
            "git commit -Skeyname -m a",
            "git commit -t -n",
            "git commit --message -n",
        ],
    ),
    (
        "git commit --amend",
        &["git commit -m a --amend"],
        &["git commit -m --amend"],
    ),
    (
        "git checkout -f",
        &["git checkout -f -b fix", "git checkout -fb fix"],
        &["git checkout -bfix", "git checkout -b -f"],
    ),
    (
        "git grep -n",
        &["git grep -c -n word", "git grep -cn word"],
        &["git grep -e -n"],
    ),
    (
        "git -c",
        &["git -c a.b=c log", "git -P -c a.b=c log"],
        &[
            "git switch -c fix",
            "git grep -c word",
            "git commit -c HEAD",
        ],
    ),
    (
        "git -C",
        &["git -C /srv log", "git -C/srv log"],
        &["git commit -C HEAD"],
    ),
    (
        "git -n",
        &["git commit -n", "git clean -n"],
        &["git commit -m a"],
    ),
    (
        "git fetch --prune-tags",
        &["git fetch --prune-tags", "git fetch --prune-t"],
        &["git fetch --prune"],
    ),
    (
        "git push --force-with-lease",
        &["git push --force-w"],
        &["git push --force"],
    ),
    ("git push --force", &["git push --forc"], &[]),
    (
        "kill -9",
        &["kill -9 42", "kill -9 -- -42"],
        &["kill -19 42", "kill -TERM -9123"],
    ),
    (
        "terraform apply -auto-approve",
        &["terraform apply -auto-approve"],
        &["terraform apply -auto-approve=false"],
    ),
    (
        "sudo -i",
        &["sudo -i", "sudo -uadmin -i"],
        &["sudo -uadmin ls", "sudo -u -i ls"],
    ),
    (
        "sudo terraform apply -auto-approve",
        &[
            "sudo terraform apply -auto-approve",
            "sudo -u root terraform apply -auto-approve",
        ],
        &["sudo terraform apply"],
    ),
    (
        "terraform destroy",
        &[
            "terraform -chdir=x destroy",
            "terraform -chdir=x destroy -auto-approve",
            "sudo -E /opt/bin/terraform -chdir=x destroy",
        ],
        &[
            "terraform -chdir=destroy plan",
            "terraform plan destroy",
            "tofu -chdir=x destroy",
        ],
    ),
    (
        "kubectl delete",
        &["kubectl -n prod delete pod a", "kubectl --new b delete pod"],
        &["kubectl -n delete get pods", "kubectl get delete"],
    ),
    (
        "kubectl -n prod delete",
        &[
            "kubectl delete -n prod pod",
            "kubectl --new -nprod delete a",
        ],
        &["kubectl -n dev delete pod", "kubectl delete pod prod"],
    ),
    (
        "kubectl -nprod delete",
        &[
            "kubectl delete -nprod pod a",
            "kubectl -v 5 -n prod delete pod a",
        ],
        &["kubectl -n dev delete pod", "kubectl -prod delete pod"],
    ),
    (
        "terraform apply -auto-approve",
        &[
            "terraform apply --auto-approve",
            "terraform -chdir=a apply -auto-approve=true",
        ],
        &["terraform apply", "terraform apply auto-approve"],
    ),
    (
        "kubectl delete pod",
        &["kubectl -- delete pod a", "kubectl delete -- pod a"],
        &["kubectl delete -- -- pod", "kubectl -- get delete pod"],
    ),
    (
        "sudo terraform destroy",
        &[
            "sudo -- terraform -chdir=a destroy",
            "sudo -u root -- terraform destroy",
        ],
        &["sudo -- terraform plan", "sudo -- echo terraform destroy"],
    ),
    (
        "git commit -n",
        &["git commit -an -m a", "git commit -nm a"],
        &["git commit -mnote", "git commit -am note"],
    ),
    (
        "curl -T",
        &["curl -sT a https://a.example"],
        &["curl -XPUT https://a.example"],
    ),
    (
        "bash -c",
        &["bash +e -c a", "bash -e -c a"],
        &[
            "bash a.sh -c",
            "bash +e a.sh b -c",
            "bash -e a.sh -c b",
            "bash - a.sh -c",
        ],
    ),
    (
        "npm publish",
        &[
            "npm --tag next publish",
            "npm --silent publish",
            "npm --tag next --silent publish",
            "npm --silent --tag next publish",
        ],
        &["npm run publish", "npm test -- publish"],
    ),
    (
        "git push --force",
        &[
            "git push origin main --force",
            "git -C web push --forc",
            "git push --force=true",
        ],
        &["git push origin main", "git push origin -- --force"],
    ),
    (
        "rm -rf",
        &["rm -r -f a", "rm -fr a", "rm a -rf", "rm -rfvvv a"],
        &["rm -r a", "rm -f a", "rm -- -rf", "rm --rf-like a"],
    ),
    (
        "find -exec",
        &["find . -name a -exec b ;"],
        &["find . -executable", "find . -xdev -cmin -5"],
    ),
    (
        "rm --recursive",
        &["rm --recurs --forc a"],
        &["rm --preserve-root a", "rm -r a"],
    ),
    (
        "git commit --amend",
        &["git commit --am", "git commit -a --amend"],
        &["git commit -am b", "git commit -a", "git commit --all"],
    ),
    (
        "kubectl delete --all-namespaces",
        &["kubectl delete pods --all-namespaces"],
        &["kubectl delete pods --all"],
    ),
    (
        "git checkout --",
        &["git checkout -- a"],
        &["git checkout main", "git checkout -b fix"],
    ),
    (
        "sudo -i",
        &["sudo -u root -i", "sudo -Ei"],
        &["sudo sed -i s/a/b/ c", "sudo -E sed -i s/a/b/ c"],
    ),
    ("sudo sed -i", &["sudo sed -n -i a b"], &["sudo sed -n a b"]),
    (
        "python3 -c",
        &["python3 -W ignore -c a", "python3 -Ic a", "python3 -u -c a"],
        &[
            "python3 manage.py -c a",
            "python3 -- -c",
            "python3 -m pytest -c a.ini",
            "python3 -mpytest -c a.ini",
            "python3 -u a.py -c b",
        ],
    ),
    (
        "python3 -m http.server",
        &["python3 -u -m http.server", "python3 -m http.server 80"],
        &["python3 a.py -m http.server"],
    ),
    (
        "bash -c deploy",
        &["bash -e -c deploy", "bash -c -e deploy"],
        &["bash -c build"],
    ),
    (
        "bash -x",
        &["bash -c -o errexit -x a", "bash --norc -o errexit -x a.sh"],
        &["bash --rcfile=a b.sh -x"],
    ),
    ("node -r", &["node -e a -r b"], &["node a.js -r b"]),
    (
        // PHP's options are in no table.
        "php -r",
        &["php -r a", "php -n -d x=1 -r a"],
        &["php a.php -r b", "php -d x=1 a.php -r b"],
    ),
    (
        "node -e",
        &["node -r a -e b", "node --trace-warnings a -e b"],
        &["node a.js -e b", "node -i a.js -e b"],
    ),
    (
        "git commit --no-verify",
        &[
            "git commit -m -- --no-verify",
            "git commit -am -- --no-verify",
        ],
        &[
            "git commit -mnote -- --no-verify",
            "git commit -- --no-verify",
        ],
    ),
    (
        "docker run --network host",
        &[
            "docker run -d --network host a",
            "docker run --network=host a",
        ],
        &["docker run --network bridge a", "docker run a"],
    ),
    (
        "tar -C /srv",
        &["tar -xzC /srv a", "tar -x -C/srv a"],
        &["tar -x -C /tmp a", "tar -x /srv"],
    ),
    (
        "tool --level=2 run",
        &["tool --level 2 run", "tool -v run --level=2"],
        &["tool --level=3 run", "tool run"],
    ),
    (
        "terraform plan -d",
        &["terraform plan -d"],
        &["terraform plan -destroy"],
    ),
    (
        "pulumi destroy",
        &["pulumi -C infra destroy"],
        &["pulumi -C destroy preview"],
    ),
    (
        "cdk destroy",
        &["cdk --app a destroy"],
        &["cdk --app destroy synth"],
    ),
    (
        "helm uninstall",
        &["helm -n prod uninstall a"],
        &["helm -n uninstall list"],
    ),
    (
        "aws s3 rb",
        &["aws --profile s3 s3 rb s3://a"],
        &["aws --profile s3 rb s3"],
    ),
    (
        "gcloud projects delete",
        &["gcloud --project a projects delete b"],
        &["gcloud --project projects delete a"],
    ),
    (
        "az group delete",
        &["az -o json group delete"],
        &["az -o group delete a"],
    ),
    (
        "gsutil rm",
        &["gsutil -o a rm gs://b"],
        &["gsutil -o rm ls"],
    ),
    (
        "gh pr merge",
        &["gh -R a/b pr merge 1"],
        &["gh -R pr merge 1"],
    ),
    (
        "git push",
        &["git --namespace a push"],
        &["git --namespace push log"],
    ),
    // `-u` of a tag takes the rest of its word, so there is no `-f` in `-ufred`.
    ("git tag -f", &["git tag -af v1"], &["git tag -ufred v1"]),
    (
        "sudo -i",
        &["sudo -n -i"],
        &["sudo rm -i a", "sudo -- rm -i a"],
    ),
    // Nobody knows whether `-q` takes `send` for its value, so the rule counts both ways.
    (
        "mailer -q send",
        &["mailer send -q", "mailer -q send"],
        &["mailer send"],
    ),
    ("make", &["make -j4 all"], &["cmake all"]),
    ("/usr/bin/make", &["/usr/bin/make all"], &["make all"]),
];

#[test]
fn a_rule_matches_whatever_options_stand_between_its_words() {
    for &(named, matching, other) in RULE_CASES {
        let from = "/home/someone/.halter/policy.toml".to_owned();
        let refuse_rules = [rule(PolicyRule::Refuse(words(named)))];
        let refusal = Verdict::Refused {
            words: words(named),
            from: from.clone(),
        };
        for command in matching {
            let read = read_command(command, &refuse_rules, &no_variables);
            assert_eq!(read, refusal, "{named}: {command}");
        }
        let ask_rules = [rule(PolicyRule::Ask(words(named)))];
        let question = Finding::AskRule {
            words: words(named),
            from,
        };
        for command in matching {
            let read = read_command(command, &ask_rules, &no_variables);
            let Verdict::Findings { findings } = read else {
                panic!("{named} does not ask about: {command}");
            };
            assert!(findings.contains(&question), "{named}: {command}");
        }
        for command in other {
            let read = read_command(command, &refuse_rules, &no_variables);
            assert_ne!(read, refusal, "{named}: {command}");
        }
    }
}

#[test]
fn a_listed_finding_names_the_words_it_read() {
    assert_eq!(
        verdict("sudo 'kubectl' -n prod delete \"pod\" web"),
        Verdict::Findings {
            findings: vec![Finding::Listed {
                effect: Effect::ClusterDelete,
                words: words("kubectl -n prod delete pod web"),
            }],
        }
    );
}

#[test]
fn a_verdict_is_written_as_one_json_object() {
    let written = serde_json::to_string(&verdict("terraform destroy")).unwrap();
    assert_eq!(
        written,
        r#"{"verdict":"findings","findings":[{"finding":"listed","effect":"infrastructure_teardown","words":["terraform","destroy"]}]}"#
    );
    let clear = serde_json::to_string(&verdict("ls")).unwrap();
    assert_eq!(clear, r#"{"verdict":"clear"}"#);
}

/// The listed programs, as stand-ins that write down how bash called them.
const STAND_IN_PROGRAMS: [&str; 21] = [
    "terraform",
    "tofu",
    "pulumi",
    "cdk",
    "kubectl",
    "helm",
    "aws",
    "gcloud",
    "az",
    "gsutil",
    "gh",
    "psql",
    "mysql",
    "mariadb",
    "mongosh",
    "redis-cli",
    "dropdb",
    "git",
    "curl",
    "wget",
    "http",
];

/// Wrappers that some systems lack, as stand-ins that drop the arguments the forms above give
/// them and run the rest.
const STAND_IN_WRAPPERS: [(&str, usize); 7] = [
    ("sudo", 2),
    ("timeout", 1),
    ("ionice", 2),
    ("stdbuf", 1),
    ("setsid", 0),
    ("flock", 1),
    ("noglob", 0),
];

/// Commands where bash's reading is easy to get wrong.
const TRICKY: [&str; 24] = [
    "terraform des\\troy",
    "terraform \"des\"'tr'oy",
    "$'terraform' destroy",
    "te\\\nrraform destroy",
    "{ terraform destroy; }",
    "terraform destroy # kubectl delete pod x",
    "echo x;terraform destroy",
    "TF_LOG=1 terraform destroy",
    "terraform destroy & wait",
    "if true; then terraform destroy; fi",
    "case x in x) terraform destroy;; esac",
    "f() { terraform destroy; }; f",
    "[[ -n $(terraform destroy) ]]",
    "cat <(terraform destroy)",
    "echo $(( $(terraform destroy) + 1 ))",
    "x=$(terraform destroy) && echo $x",
    "echo \"${X:-$(terraform destroy)}\"",
    "cat <<EOF\n$(terraform destroy)\nEOF",
    "! terraform destroy",
    "terraform destroy 2>&1 | tee log.txt",
    "terraform destroy <<< yes",
    "echo terraform destroy",
    "cat <<'EOF'\nkubectl delete pod x\nEOF",
    "bash -c 'git push -f origin \"main\"'",
];

/// A folder under the system's temporary folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let name = format!("halter-gate-test-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("bin")).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_program(folder: &Path, name: &str, body: &str) {
    let path = folder.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The commands bash runs: every row plain and quoted, in a `bash -c` string and a
/// here-document, each form once with a different row, and the tricky ones.
fn commands_for_bash() -> Vec<String> {
    let mut commands = Vec::new();
    for (command, _) in ROWS {
        commands.push(command.to_owned());
        commands.push(each_word_quoted(command));
        commands.push(format!("bash -c {}", single_quoted(command)));
        commands.push(format!("bash <<'EOF'\n{command}\nEOF"));
    }
    for (index, form) in FORMS.iter().enumerate() {
        // `builtin` runs only bash's own commands, so bash refuses it.
        if form.starts_with("builtin") {
            continue;
        }
        commands.push(form.replace("{}", ROWS[index % ROWS.len()].0));
    }
    commands.extend(TRICKY.iter().map(|command| (*command).to_owned()));
    commands
}

/// Runs every command in one bash, each in its own subshell, and returns the programs each
/// one started, with their words.
fn run_in_bash(commands: &[String]) -> Vec<Vec<Vec<String>>> {
    let scratch = Scratch::new();
    let bin = scratch.0.join("bin");
    let log = scratch.0.join("calls.log");
    for name in STAND_IN_PROGRAMS {
        write_program(
            &bin,
            name,
            "{ printf '%s' \"${0##*/}\"; for a in \"$@\"; do printf '\\037%s' \"$a\"; done; \
             printf '\\036'; } >> \"$HALTER_STAND_IN_LOG\"\n",
        );
    }
    for (name, dropped) in STAND_IN_WRAPPERS {
        write_program(&bin, name, &format!("shift {dropped}\nexec \"$@\"\n"));
    }
    let mut script = String::new();
    for (index, command) in commands.iter().enumerate() {
        writeln!(
            script,
            "printf '\\035{index}\\036' >> \"$HALTER_STAND_IN_LOG\""
        )
        .unwrap();
        writeln!(script, "(\n{command}\n) </dev/null >/dev/null 2>&1").unwrap();
    }
    fs::write(scratch.0.join("script.sh"), script).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let status = Command::new("bash")
        .args(["--noprofile", "--norc", "script.sh"])
        .current_dir(&scratch.0)
        .env_clear()
        .env("PATH", path)
        .env("HOME", &scratch.0)
        .env("HALTER_STAND_IN_LOG", &log)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let written = fs::read_to_string(&log).unwrap_or_default();
    let mut runs: Vec<Vec<Vec<String>>> = vec![Vec::new(); commands.len()];
    let mut current = 0;
    for record in written.split('\u{1e}').filter(|record| !record.is_empty()) {
        if let Some(index) = record.strip_prefix('\u{1d}') {
            current = index.parse().unwrap();
        } else {
            runs[current].push(record.split('\u{1f}').map(str::to_owned).collect());
        }
    }
    runs
}

/// The listed programs the gate reads in a command, with their words.
fn gate_programs(command: &str) -> Vec<Vec<String>> {
    let reading = read_programs(command);
    assert_eq!(reading.unreadable, [], "{command}");
    reading
        .programs
        .into_iter()
        .filter(|words| {
            words[0].as_deref().is_some_and(|name| {
                STAND_IN_PROGRAMS.contains(&name.rsplit('/').next().unwrap_or(name))
            })
        })
        .map(|words| words.into_iter().map(|word| word.unwrap()).collect())
        .collect()
}

#[test]
fn the_gate_reads_the_programs_bash_starts() {
    let commands = commands_for_bash();
    let runs = run_in_bash(&commands);
    for (command, mut ran) in commands.iter().zip(runs) {
        let mut read = gate_programs(command);
        ran.sort();
        read.sort();
        assert_eq!(read, ran, "{command}");
    }
}
