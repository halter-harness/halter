//! `halter models get`: shows an open model, asks, downloads it, checks it and tests it.

use std::io::{self, IsTerminal};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::duration_words::duration;
use halter_core::model_list::{ModelList, ToolCalls};
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{Machine, ModelLink, NotTested, SearchText, TemplateRule};
use tokio::runtime::Handle;

use super::{from_disk, rules_here};
use crate::exit::Outcome;
use crate::halter_home::halter_home;
use crate::hub_work::{Came, Download, models_of, own_hub_key};
use crate::models_here::MACHINE;
use crate::open_models::{DownloadsHere, Offer, OpenModels, Wanted};
use crate::page_command::{Ending, can_ask, unless_stopped, width};
use crate::page_lines::{safe, size_words};
use crate::typed_answer::{ask, is_yes, print};
use crate::ui::download_words::progress_words;
use crate::ui::model_page::offer_page::{PageText, refusal};

/// Gets the model called `name`, or the one in the file at that path. With `yes` a model that a maker or
/// an uploader that Halter knows uploaded is downloaded without a question.
pub(super) fn get(name: &str, yes: bool) -> Outcome {
    let stopped = "stopped; the same command goes on with a download that had begun";
    unless_stopped(get_it(name, yes), stopped)
}

async fn get_it(name: &str, yes: bool) -> Result<Ending, Outcome> {
    let (_, setting) = rules_here()?;
    let home = halter_home().map_err(Outcome::CannotRun)?;
    let here = downloads_here(&home, setting).await?;
    let is_file = Path::new(name).is_file();
    let link = match (ModelLink::named(name), SearchText::of(name)) {
        _ if is_file => None,
        (Some(link), _) | (None, SearchText::Link(link)) => Some(link),
        (None, SearchText::Words(_) | SearchText::OtherVersion | SearchText::OtherLink) => {
            return Err(Outcome::CannotRun(safe(&format!(
                "{name} is neither a file nor the name of a model on Hugging Face, such as owner/name"
            ))));
        }
    };
    let Some(link) = link else {
        return from_disk::add(Path::new(name), &home, &here, yes).await;
    };
    let models = models_of(own_hub_key(setting).as_ref()).map_err(Outcome::CannotRun)?;
    let offer = models.look(&link, Wanted::LargestThatFits, &here.machine);
    let offer = offer
        .await
        .map_err(|why| Outcome::CannotRun(safe(&refusal(&why).join(" "))))?;
    if !agreed_to(&offer, &here, yes).await? {
        return Ok((
            String::new(),
            Outcome::Shown("nothing was downloaded".to_owned()),
        ));
    }
    let list = ModelList::read(&home).map_err(|why| Outcome::CannotRun(why.to_string()))?;
    let came = downloaded(models, &offer, &list).await?;
    Ok(ending(&came))
}

/// What there is to know of this machine, or why it runs no models.
async fn downloads_here(home: &Path, setting: SandboxSetting) -> Result<DownloadsHere, Outcome> {
    let cannot = |why: &str| Outcome::CannotRun(format!("Halter runs no models here: {why}"));
    if setting == SandboxSetting::Outside {
        return Err(cannot("they need its own sandbox, which is switched off"));
    }
    let machine = Machine::this_one().await;
    let machine = machine.map_err(|error| cannot(&error.to_string()))?;
    let machine = machine.ok_or_else(|| cannot("llama.cpp has no program for this machine"))?;
    let list = ModelList::read(home).map_err(|why| Outcome::CannotRun(why.to_string()))?;
    Ok(DownloadsHere::look(home, &list, machine, MACHINE))
}

/// Shows what there is to know of `offer`, and says whether the user agreed to download it.
async fn agreed_to(offer: &Offer, here: &DownloadsHere, yes: bool) -> Result<bool, Outcome> {
    let page = PageText::of_offer(offer.clone(), here, width());
    agreed(&page, "Download it?", yes && can_go_unseen(offer), yes).await
}

/// Whether the user can agree to `offer` without having seen it. Only the word of a maker or an
/// uploader that Halter knows stands in for their own look.
fn can_go_unseen(offer: &Offer) -> bool {
    offer.rule == TemplateRule::OfTheFile
}

/// Shows `page` and asks `question`, unless the user `said_yes` already for a model like this one. With
/// `yes` they tried to.
pub(super) async fn agreed(
    page: &PageText,
    question: &str,
    said_yes: bool,
    yes: bool,
) -> Result<bool, Outcome> {
    print(&format!("{}\n", safe(&page.text)))?;
    if let Some(why) = &page.why_not {
        return Err(Outcome::CannotRun(safe(why)));
    }
    if said_yes {
        return Ok(true);
    }
    if !can_ask() {
        return Err(Outcome::CannotRun(
            if yes {
                "--yes counts only for a model from a maker or an uploader that Halter knows, and \
                 anybody else's needs a yes at a terminal"
            } else {
                "nobody is at a terminal to say yes; --yes says it for a model from a maker or an \
                 uploader that Halter knows"
            }
            .to_owned(),
        ));
    }
    Ok(is_yes(&ask(&format!("{question} [y/N] ")).await?))
}

/// Downloads `offer` and tests it, and shows how far it is where someone looks on.
async fn downloaded(models: OpenModels, offer: &Offer, list: &ModelList) -> Result<Came, Outcome> {
    let model = offer.to_get(list);
    let total = size_words(offer.files().bytes());
    let begun = SystemClock.now();
    let mut download = Download::begin(&Handle::current(), models, model);
    let shows = io::stdout().is_terminal();
    let came = download
        .watched(&SystemClock, |loading| {
            if shows {
                // The last line of this command says what went wrong, if the terminal has gone.
                let _ = print(&in_place(&safe(&progress_words(loading))));
            }
        })
        .await;
    if shows {
        print(&in_place(""))?;
    }
    let came = came.map_err(|why| Outcome::CannotRun(safe(&why)))?;
    let took = SystemClock.now().duration_since(begun).as_secs();
    let took = duration(took.unsigned_abs());
    print(&format!(
        "{total} is here after {took}.\nThe SHA-256 checksum matches and the file checks passed.\n"
    ))?;
    Ok(came)
}

/// `words` in the place of what the row of the cursor shows.
fn in_place(words: &str) -> String {
    format!("\r\x1b[K{words}")
}

/// What is said once a model is here.
pub(super) fn ending(came: &Came) -> Ending {
    let id = safe(&came.id);
    let cannot = (String::new(), Outcome::CannotRun(safe(&came.in_short())));
    let told = match &came.test {
        Ok(test) => {
            let calls = match test.tool_calls {
                ToolCalls::Fail => return cannot,
                ToolCalls::Work => "The tool call test passed.",
                ToolCalls::Unclear => "The tool call test did not show whether it can call tools.",
            };
            let speed = test.speed.map_or_else(String::new, |speed| {
                format!(" Generation runs at {} tokens/s.", speed.generation)
            });
            format!("{calls}{speed}")
        }
        Err(NotTested::NotNow(why)) => format!(
            "Halter tests it before its first use, since now {}.",
            safe(why)
        ),
        Err(NotTested::DoesNotRun(_)) => return cannot,
    };
    let next = format!("{id} is ready; halter models use {id} starts new sessions with it");
    (format!("{told}\n\n"), Outcome::Shown(next))
}

#[cfg(test)]
mod tests {
    use halter_core::model_list::{ModelSpeed, ModelTest};
    use halter_models::Fit;

    use super::*;
    use crate::hub_work::tests::made_up_came;
    use crate::open_models::tests::{
        made_up_changed_offer, made_up_downloads, made_up_offer, made_up_unknown_offer,
    };

    #[test]
    fn only_a_model_from_someone_halter_knows_can_go_unseen() {
        assert!(can_go_unseen(&made_up_offer()));
        assert!(!can_go_unseen(&made_up_changed_offer()));
        assert!(!can_go_unseen(&made_up_unknown_offer()));
    }

    #[tokio::test]
    async fn a_model_from_a_known_uploader_is_agreed_to_ahead_when_it_fits() {
        let here = made_up_downloads();
        let mut offer = made_up_offer();
        assert_eq!(agreed_to(&offer, &here, true).await, Ok(true));
        offer.fit.fit = Fit::TooBig;
        assert!(agreed_to(&offer, &here, true).await.is_err());
    }

    #[tokio::test]
    async fn a_page_with_something_against_it_is_refused_also_after_a_yes() {
        let page = |why_not: Option<&str>| PageText {
            text: "made up".to_owned(),
            why_not: why_not.map(str::to_owned),
        };
        let too_big = Outcome::CannotRun("It is too big.".to_owned());
        let asked = agreed(&page(Some("It is too big.")), "Use it?", true, true).await;
        assert_eq!(asked, Err(too_big));
        assert_eq!(agreed(&page(None), "Use it?", true, true).await, Ok(true));
    }

    #[test]
    fn a_model_that_came_is_ready_unless_it_calls_no_tools() {
        let speed = Some(ModelSpeed {
            prompt_processing: 290,
            generation: 60,
        });
        let ready = "Example-Coder-30B is ready; halter models use Example-Coder-30B starts new \
                     sessions with it";
        let of = |test| {
            ending(&Came {
                test,
                ..made_up_came()
            })
        };
        let tested = |tool_calls, speed| of(Ok(ModelTest { tool_calls, speed }));
        let shown = |text: &str| (format!("{text}\n\n"), Outcome::Shown(ready.to_owned()));
        assert_eq!(
            tested(ToolCalls::Work, speed),
            shown("The tool call test passed. Generation runs at 60 tokens/s.")
        );
        assert_eq!(
            tested(ToolCalls::Unclear, None),
            shown("The tool call test did not show whether it can call tools.")
        );
        assert_eq!(
            of(Err(NotTested::NotNow("session 1 runs a model".to_owned()))),
            shown("Halter tests it before its first use, since now session 1 runs a model.")
        );
        let why = "Example-Coder-30B can't be used: it made no correct tool call in Halter's test.";
        assert_eq!(
            tested(ToolCalls::Fail, speed),
            (String::new(), Outcome::CannotRun(why.to_owned()))
        );
        let why = "Example-Coder-30B is here but does not run: it is out of memory.";
        assert_eq!(
            of(Err(NotTested::DoesNotRun("it is out of memory".to_owned()))),
            (String::new(), Outcome::CannotRun(why.to_owned()))
        );
    }
}
