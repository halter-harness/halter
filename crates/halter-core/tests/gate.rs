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
        "git -c 'alias.x=!sh -c' x \"$cmd\"",
        "git -c core.pager=less show $commit",
        "cdk synth --app \"$cmd\"",
        "cdk diff $stack",
        "helm template r ./c --post-renderer \"$cmd\"",
        "git submodule foreach \"$cmd\"",
        "git rebase -x \"$cmd\" HEAD~3",
        "git bisect run $script",
        "git config alias.p \"$value\"",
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
