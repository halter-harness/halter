//! Takes the steps of GitHub's guided setup that the settings page asks for, and keeps the terminal
//! responsive while GitHub answers.

use std::process::Stdio;

use halter_core::key_store::KeyStore;
use halter_core::policy::GITHUB_SERVER;

use super::{
    Action, Addition, Clock, Duration, FRAME, Facts, Handover, Heard, InForce, Ordering, Policy,
    PolicySettings, Screen, State, SwitchedHere, draw, heard_meanwhile, in_force_now, io,
    key_names, pin, switch_server_here, wait_here,
};
use crate::github_app::GitHubApp;
use crate::github_grant::{Grant, SignIn};
use crate::github_setup::{Before, Connection, Draft, forget, listed_here};
use crate::github_sign_in::Pending;
use crate::halter_home::pins_path;
use crate::ui::clipboard::is_over_ssh;
use crate::ui::foreground::OUTSIDE_ANY_PROJECT;
use crate::ui::settings_page::{GitHubAsk, GitHubOutcome, GitHubStep, RepositoryStep};

/// What a step came to.
#[derive(Default)]
pub(super) struct Done {
    /// What the page says of it.
    pub(super) said: Option<String>,
    /// What tells the open session.
    pub(super) action: Option<Action>,
    /// What the page shows next.
    pub(super) next: Option<GitHubStep>,
}

impl Done {
    fn said(words: &str) -> Done {
        Done {
            said: Some(words.to_owned()),
            ..Done::default()
        }
    }

    fn shows(next: GitHubStep) -> Done {
        Done {
            next: Some(next),
            ..Done::default()
        }
    }
}

const CANCELLED: &str = "GitHub setup was cancelled. No settings changed.";
const NO_APP: &str = "This build of Halter can't sign in to GitHub.";

/// Takes the step `ask`, which the user chose on the page.
pub(super) fn take<C: Clock + Clone + 'static>(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    settings: &PolicySettings,
    clock: &C,
    ask: GitHubAsk,
) -> io::Result<Done> {
    let store = handover.credentials.borrow().store().cloned();
    let Some(store) = store else {
        return Ok(Done::said(
            "Halter has nowhere to store a GitHub sign-in: neither HALTER_HOME nor HOME is set.",
        ));
    };
    let mut setup = Setup {
        screen,
        state,
        facts,
        handover,
        settings,
        store,
        clock,
    };
    let ask = match ask {
        GitHubAsk::Forget => {
            let said = forget(&setup.store);
            return Ok(Done::said(&said.map_or_else(|why| why, str::to_owned)));
        }
        GitHubAsk::ChooseRepositories(url) => {
            wait_here(open_browser(&url, clock)).map_err(io::Error::other)?;
            return Ok(Done::default());
        }
        GitHubAsk::Enable(draft) => return Ok(setup.enable(*draft)),
        ask => ask,
    };
    let Some(app) = GitHubApp::of_this_build() else {
        return Ok(Done::said(NO_APP));
    };
    match ask {
        GitHubAsk::CheckRepositories(step) => setup.check_repositories(&app, *step),
        GitHubAsk::Review(step) => setup.review(*step),
        ask => setup.connect(&app, ask),
    }
}

struct Setup<'a, C> {
    screen: &'a mut Screen,
    state: &'a mut State,
    facts: &'a Facts,
    handover: &'a Handover,
    settings: &'a PolicySettings,
    store: KeyStore,
    clock: &'a C,
}

impl<C: Clock + Clone + 'static> Setup<'_, C> {
    /// Signs in, as `ask` says, and goes on with the repositories. A new sign-in to the account that
    /// is set up already needs no other step.
    fn connect(&mut self, app: &GitHubApp, ask: GitHubAsk) -> io::Result<Done> {
        let connection = match self.connection(app, &ask)? {
            Ok(Some(connection)) => connection,
            Ok(None) => return Ok(Done::said(CANCELLED)),
            Err(why) => {
                let failed = GitHubOutcome::SignInFailed { why, retry: ask };
                return Ok(Done::shows(GitHubStep::Outcome(failed)));
            }
        };
        if ask == GitHubAsk::SignInAgain && connection.is_set_up() {
            return Ok(match connection.save_sign_in(&self.store) {
                Ok(()) => self.signed_in_again(connection.login()),
                Err(why) => {
                    let failed = GitHubOutcome::SignInFailed { why, retry: ask };
                    Done::shows(GitHubStep::Outcome(failed))
                }
            });
        }
        let step = RepositoryStep::new(connection, app.installation_url());
        self.check_repositories(app, step)
    }

    /// The account that the user signed in to, or none when they cancelled.
    fn connection(
        &mut self,
        app: &GitHubApp,
        ask: &GitHubAsk,
    ) -> io::Result<Result<Option<Connection>, String>> {
        let mut before = match Before::read(self.settings, &self.store) {
            Ok(before) => before,
            Err(why) => return Ok(Err(why)),
        };
        if *ask != GitHubAsk::SignInAgain {
            let (policy, store) = (before.policy.clone(), self.store.clone());
            let clock = self.clock.clone();
            let sign_in =
                |connection: &str| SignIn::of_this_user(connection, &policy, &store, clock);
            let looking = "Looking for an existing GitHub sign-in.";
            match self.until(looking, None, before.reuse(app, sign_in))? {
                Some(Ok(Some(grant))) => return Ok(Ok(Some(before.connected(grant)))),
                Some(Ok(None)) => {}
                Some(Err(why)) => return Ok(Err(why)),
                None => return Ok(Ok(None)),
            }
        }
        let grant = self.sign_in(app, &before.policy)?;
        Ok(grant.map(|grant| grant.map(|grant| before.connected(grant))))
    }

    fn sign_in(
        &mut self,
        app: &GitHubApp,
        policy: &Policy,
    ) -> io::Result<Result<Option<Grant>, String>> {
        let refused = crate::hosted_servers::refused_hosts(policy);
        let clock = self.clock;
        let asking = "Getting a sign-in code from GitHub.";
        let pending = match self.until(asking, None, Pending::begin(app, &refused, clock))? {
            Some(Ok(pending)) => pending,
            Some(Err(why)) => return Ok(Err(why)),
            None => return Ok(Ok(None)),
        };
        let (code, url) = (pending.code(), Pending::URL);
        let message =
            format!("Enter {code} on GitHub.\n{url}\nWaiting for you to authorize Halter.");
        let signed_in = self.until(&message, Some((code, url)), async {
            let opening = open_browser(url, clock);
            let finishing = pending.finish(app, &refused, clock);
            let ((), grant) = tokio::join!(opening, finishing);
            grant
        })?;
        Ok(signed_in.transpose())
    }

    fn check_repositories(
        &mut self,
        app: &GitHubApp,
        mut step: RepositoryStep,
    ) -> io::Result<Done> {
        if let Err(why) = step.connection.update_policy(self.settings) {
            step.access = Err(why).into();
            return Ok(Done::shows(GitHubStep::Repositories(Box::new(step))));
        }
        let checking = "Checking repository access on GitHub.";
        let found = self.until(checking, None, step.connection.example_repository(app))?;
        Ok(match found {
            None => Done::said(CANCELLED),
            Some(found) => {
                step.access = found.into();
                Done::shows(GitHubStep::Repositories(Box::new(step)))
            }
        })
    }

    /// Looks at the tools. When that fails the user stays at the repositories, still signed in.
    fn review(&mut self, mut step: RepositoryStep) -> io::Result<Done> {
        let clock = self.clock;
        let mut connection = step.connection.clone();
        let ready = connection.update_policy(self.settings);
        let draft = match ready.and_then(|()| pins_path()) {
            Err(why) => Some(Err(why)),
            Ok(pins) => {
                let checking = "Checking the tools GitHub offers.";
                self.until(checking, None, connection.review(&pins, clock, listed_here))?
            }
        };
        Ok(match draft {
            None => Done::said(CANCELLED),
            Some(Ok(draft)) => Done::shows(GitHubStep::Review(Box::new(draft))),
            Some(Err(why)) => {
                step.access = Err(why).into();
                Done::shows(GitHubStep::Repositories(Box::new(step)))
            }
        })
    }

    fn enable(&mut self, draft: Draft) -> Done {
        let is_another = draft.is_another_connection();
        let saved = pins_path().and_then(|pins| {
            draft.save(self.settings, &self.store, &pins, self.clock, listed_here)
        });
        // Part of it can be in the file after a failure too.
        self.state.settings_changed = true;
        match saved {
            Err(why) => Done::shows(GitHubStep::Outcome(GitHubOutcome::EnableFailed(why))),
            Ok(()) => self.in_the_session(is_another),
        }
    }

    fn signed_in_again(&mut self, login: &str) -> Done {
        let in_project = self.settings.read().is_ok_and(|policy| {
            let on = &policy.extensions.project_servers;
            on.contains(GITHUB_SERVER)
        });
        if in_project {
            return self.in_the_session(false);
        }
        Done::said(&format!("Signed in to GitHub again as @{login}."))
    }

    /// Has the open session use GitHub where it can. One that runs with a sign-in that
    /// `is_another` took the place of goes on without it.
    fn in_the_session(&mut self, is_another: bool) -> Done {
        self.state.server_approved(GITHUB_SERVER);
        let in_force = in_force_now(self.state, self.facts, self.handover);
        let runs_with_it = in_force.servers.iter().any(|name| name == GITHUB_SERVER);
        if is_another && runs_with_it {
            return Done::shows(GitHubStep::Outcome(GitHubOutcome::NeedsNewSession(None)));
        }
        let switched = switch_server_here(GITHUB_SERVER, true, self.state, &in_force);
        let in_force = in_force_now(self.state, self.facts, self.handover);
        Done {
            next: Some(GitHubStep::Outcome(outcome(&switched, &in_force))),
            action: switched.into_action(),
            ..Done::default()
        }
    }

    /// Waits for `work` with `message` on the page, or returns none once the user stops it. What
    /// `copy` holds, a code and a link, can be copied meanwhile.
    fn until<T>(
        &mut self,
        message: &str,
        copy: Option<(&str, &str)>,
        work: impl Future<Output = T>,
    ) -> io::Result<Option<T>> {
        if let Some(page) = self.state.settings_page() {
            page.github_waiting(message, copy.is_some());
        }
        let keys = key_names::this_machine();
        wait_here(async {
            let mut work = pin!(work);
            loop {
                let now = self.clock.now();
                self.screen
                    .draw(|frame| draw(frame, self.state, self.facts, &keys, now))?;
                if self.handover.stop_picking.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                tokio::select! {
                    done = &mut work => return Ok(Some(done)),
                    () = self.clock.sleep(FRAME) => {}
                }
                let heard = heard_meanwhile(self.state)?;
                let copied = match (heard, copy) {
                    (Heard::Stop, _) => return Ok(None),
                    (Heard::CopyCode, Some((code, _))) => code,
                    (Heard::CopyLink, Some((_, link))) => link,
                    _ => continue,
                };
                let out = self.screen.backend_mut();
                let copied = self.handover.clipboard.copy(copied, out)?;
                self.state.take_copied(copied);
            }
        })
        .map_err(io::Error::other)?
    }
}

/// What the page says once GitHub was switched on like this and the open session goes by `in_force`.
fn outcome(switched: &SwitchedHere, in_force: &InForce) -> GitHubOutcome {
    let joins = Addition::Server(GITHUB_SERVER.to_owned());
    match switched {
        SwitchedHere::Failed(why) => GitHubOutcome::NeedsNewSession(Some(why.clone())),
        SwitchedHere::Told(_) => GitHubOutcome::Ready,
        SwitchedHere::AtTheNextPrompt => GitHubOutcome::NextPrompt,
        SwitchedHere::Not if in_force.uses(GITHUB_SERVER) => GitHubOutcome::Ready,
        SwitchedHere::Not if in_force.joining.contains(&joins) => GitHubOutcome::NextPrompt,
        SwitchedHere::Not => GitHubOutcome::NeedsNewSession(None),
    }
}

/// The system's own program that opens an address. It runs outside the sandbox, so it is never
/// looked for in the user's `PATH`, where a project's folder can stand.
const OPENER: &str = if cfg!(target_os = "macos") {
    "/usr/bin/open"
} else {
    "/usr/bin/xdg-open"
};

/// Where that program, a script on Linux, finds the browser.
const OPENER_PATH: &str = "/usr/local/bin:/usr/bin:/bin:/snap/bin";

/// Opens `url` in the user's browser. When there is none, or it is on another machine, nothing
/// happens: the page has the address to copy.
async fn open_browser(url: &str, clock: &impl Clock) {
    if is_over_ssh(|key| std::env::var(key).ok()) {
        return;
    }
    tokio::select! {
        _ = opener(url).status() => (),
        () = clock.sleep(Duration::from_secs(2)) => (),
    }
}

fn opener(url: &str) -> tokio::process::Command {
    let mut opener = tokio::process::Command::new(OPENER);
    opener
        .arg(url)
        .env("PATH", OPENER_PATH)
        .current_dir(OUTSIDE_ANY_PROJECT)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    opener
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::ui::settings_page::tests::in_force;

    #[test]
    fn nothing_in_the_users_path_can_take_the_place_of_what_opens_the_browser() {
        let command = opener("https://github.com/login/device");
        let command = command.as_std();
        assert!(Path::new(command.get_program()).is_absolute());
        let folders: Vec<_> = command
            .get_envs()
            .filter(|(name, _)| *name == "PATH")
            .flat_map(|(_, value)| std::env::split_paths(value.unwrap()))
            .collect();
        let expected = ["/usr/local/bin", "/usr/bin", "/bin", "/snap/bin"];
        assert!(
            folders
                .iter()
                .map(PathBuf::as_path)
                .eq(expected.map(Path::new))
        );
        assert!(command.get_args().eq(["https://github.com/login/device"]));
    }

    #[test]
    fn the_page_says_from_when_on_the_open_session_has_github() {
        let without = in_force();
        let mut with = in_force();
        with.servers = vec![GITHUB_SERVER.to_owned()];
        let mut joining = in_force();
        joining.joining = BTreeSet::from([Addition::Server(GITHUB_SERVER.to_owned())]);
        let failed = SwitchedHere::Failed("Made up.".to_owned());
        for (switched, in_force, expected) in [
            (SwitchedHere::Not, &with, GitHubOutcome::Ready),
            (SwitchedHere::Not, &joining, GitHubOutcome::NextPrompt),
            (
                SwitchedHere::Not,
                &without,
                GitHubOutcome::NeedsNewSession(None),
            ),
            (
                SwitchedHere::AtTheNextPrompt,
                &without,
                GitHubOutcome::NextPrompt,
            ),
            (
                failed,
                &without,
                GitHubOutcome::NeedsNewSession(Some("Made up.".to_owned())),
            ),
        ] {
            assert_eq!(outcome(&switched, in_force), expected);
        }
    }
}
