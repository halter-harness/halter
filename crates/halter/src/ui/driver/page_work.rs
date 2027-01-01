//! Does what the keys on the page of the project's pages ask for.

use std::path::PathBuf;
use std::{fs, io};

use halter_core::clock::SystemClock;
use halter_core::show_tool::NotEdited;
use halter_core::shown_page::ShownPage;

use super::{Facts, Handover, Screen, State, edited};
use crate::show_setup::Pages;
use crate::ui::clipboard::is_over_ssh;
use crate::ui::file_answers::NO_PAGES;
use crate::ui::item_lines::plain;
use crate::ui::page_copy::{self, Saved};
use crate::ui::pages_page::{Copy, Edited, Here, PagesAsk, WayIn};

/// What the user is told, or shown next.
enum Next {
    /// The list, with this in a note when there is something to say.
    List(Option<String>),
    /// The question whether this may go to its place.
    WhetherToSave(Copy),
    /// The question which text the file is to have.
    WhichText(Edited),
    /// That this is not in its file, for the reason in the title.
    Unwritten(String, Edited),
    /// The list, and these words in full under a title.
    Tell(&'static str, String),
    /// How to get to a page from another machine.
    WayIn(WayIn),
    /// What was there, with this in a note.
    Stay(String),
}

/// Does `ask`, and shows what came of it.
pub(super) fn do_with_pages(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    ask: PagesAsk,
) -> io::Result<()> {
    let Some(pages) = &handover.pages else {
        state.note = Some(NO_PAGES.to_owned());
        return Ok(());
    };
    let next = match ask {
        PagesAsk::Show => Next::List(None),
        PagesAsk::LeadTo(page) => way_in(handover, pages, &page),
        PagesAsk::Save(copy) => match page_copy::save(&copy, &pages.browser.store()) {
            Ok(Saved::There) => {
                let place = plain(&copy.place.to_string_lossy());
                Next::List(Some(format!("The copy is at {place}.")))
            }
            Ok(Saved::Asks(copy)) => Next::WhetherToSave(copy),
            Err(why) => Next::Stay(why),
        },
        PagesAsk::Edit(page, source) => edit(screen, handover, pages, page, source)?,
        PagesAsk::Replace(edited) => {
            let now = handover.runtime.block_on(pages.editor.text(&edited.source));
            write(handover, pages, edited, now.ok().as_deref())
        }
        PagesAsk::Delete(page) => {
            let store = pages.browser.store();
            let deleted = handover.runtime.block_on(store.delete(&page, &SystemClock));
            Next::List(Some(match deleted {
                Ok(()) => "The page is deleted.".to_owned(),
                Err(why) => format!("The page was not deleted: {why}."),
            }))
        }
    };
    match next {
        Next::List(said) => {
            list(state, facts, pages);
            if said.is_some() {
                state.note = said;
            }
        }
        Next::WhetherToSave(copy) => state.ask_about_copy(copy),
        Next::WhichText(edited) => state.ask_which_text(edited),
        Next::Unwritten(title, edited) => state.say_unwritten(title, edited),
        Next::Tell(title, words) => {
            list(state, facts, pages);
            state.tell_on_pages(title, &words);
        }
        Next::WayIn(way_in) => state.lead_to_page(way_in),
        Next::Stay(said) => state.note = Some(said),
    }
    Ok(())
}

/// Shows the pages as they are now.
fn list(state: &mut State, facts: &Facts, pages: &Pages) {
    match pages.browser.store().pages() {
        Ok(listed) => {
            let here = Here {
                workspace: facts.workspace.clone(),
                home: std::env::var_os("HOME").map(PathBuf::from),
                has_browser: pages.browser.has_browser(),
            };
            state.show_pages(listed, here);
        }
        Err(why) => state.note = Some(format!("Halter can't list the pages: {why}.")),
    }
}

fn way_in(handover: &Handover, pages: &Pages, page: &ShownPage) -> Next {
    match handover.runtime.block_on(pages.browser.address_of(page)) {
        Ok((address, port)) => Next::WayIn(WayIn {
            address,
            forward: forward_command(port, |name| std::env::var(name).ok()),
        }),
        Err(why) => Next::Stay(why),
    }
}

/// The command for the user's own machine that brings `port` there, when `variable` says that Halter
/// runs over SSH. The page's cookie and its checks need the same port at both ends.
fn forward_command(port: u16, variable: impl Fn(&str) -> Option<String>) -> Option<String> {
    if !is_over_ssh(&variable) {
        return None;
    }
    // Its four words are the user's address and port, and this machine's.
    let connection = variable("SSH_CONNECTION").unwrap_or_default();
    let words: Vec<&str> = connection.split_whitespace().collect();
    let (host, ssh_port) = match words.as_slice() {
        [_, _, host, "22"] => (*host, String::new()),
        [_, _, host, port] => (*host, format!("-p {port} ")),
        _ => ("this-machine", String::new()),
    };
    let user = variable("USER").map_or_else(String::new, |user| format!("{user}@"));
    Some(format!(
        "ssh {ssh_port}-L {port}:127.0.0.1:{port} {user}{host}"
    ))
}

/// Has the user change the file of `page`, which is at `source`, in their editor. A file that can't be
/// read begins as the newest version that Halter kept.
fn edit(
    screen: &mut Screen,
    handover: &Handover,
    pages: &Pages,
    page: String,
    source: PathBuf,
) -> io::Result<Next> {
    if let Some(why) = pages.editor.keeps_out(&source) {
        let words = format!("{}: {why}.", plain(&source.to_string_lossy()));
        return Ok(Next::Tell("The page can't be edited", words));
    }
    let was = handover.runtime.block_on(pages.editor.text(&source));
    let text = was
        .clone()
        .or_else(|why| newest_text(pages, &page).ok_or(why));
    let text = match text {
        Ok(text) => text,
        Err(why) => {
            let source = plain(&source.to_string_lossy());
            return Ok(Next::Stay(format!("{source} can't be read: {why}.")));
        }
    };
    // The editor's file has its last line end taken off when it comes back.
    let (body, line_end) = match text.strip_suffix('\n') {
        Some(body) => (body, "\n"),
        None => (text.as_str(), ""),
    };
    let mut changed = match edited(screen, handover, &text)? {
        Ok(changed) => changed,
        Err(why) => return Ok(Next::Stay(format!("The page was not changed: {why}."))),
    };
    if changed == body {
        return Ok(Next::Stay("The page was not changed.".to_owned()));
    }
    changed.push_str(line_end);
    // Kept before anything else can go wrong, such as a key that closes the question after this.
    let kept = pages.browser.store().put_aside(&page, &source, &changed);
    let edited = Edited {
        page,
        source,
        text: changed,
        kept: kept.map_err(|why| why.to_string()),
    };
    Ok(write(handover, pages, edited, was.ok().as_deref()))
}

fn newest_text(pages: &Pages, page: &str) -> Option<String> {
    let store = pages.browser.store();
    let newest = store.newest(page).ok()??;
    store.text(page, newest).ok()?
}

/// Makes `edited` the whole of its file, which held `was`. Until it is there, the file that keeps it
/// stays.
fn write(handover: &Handover, pages: &Pages, edited: Edited, was: Option<&str>) -> Next {
    let replacing = pages.editor.replace(&edited.source, was, &edited.text);
    let replaced = handover.runtime.block_on(replacing);
    if matches!(replaced, Ok(_) | Err(NotEdited::NotShown(_)))
        && let Ok(kept) = &edited.kept
    {
        // One that stays holds only what the page's file has now.
        let _ = fs::remove_file(kept);
    }
    match replaced {
        Ok(kept) => Next::List(Some(format!(
            "The page is at version {} now.",
            kept.version
        ))),
        Err(NotEdited::Changed) => Next::WhichText(edited),
        Err(NotEdited::NotShown(why)) => Next::Tell(
            "The page stays as it was",
            format!(
                "Your change is in the file, but it can't be shown: {}.",
                plain(&why)
            ),
        ),
        Err(NotEdited::NotWritten(why)) => {
            let title = format!("The file can't be written: {}", plain(&why));
            Next::Unwritten(title, edited)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_for_the_users_machine_leads_back_the_way_they_came() {
        let over = |connection: &'static str| {
            forward_command(4100, move |name| match name {
                "SSH_CONNECTION" => Some(connection.to_owned()),
                "USER" => Some("maya".to_owned()),
                _ => None,
            })
        };
        assert_eq!(
            over("198.51.100.7 53211 203.0.113.9 22").as_deref(),
            Some("ssh -L 4100:127.0.0.1:4100 maya@203.0.113.9")
        );
        assert_eq!(
            over("198.51.100.7 53211 203.0.113.9 2222").as_deref(),
            Some("ssh -p 2222 -L 4100:127.0.0.1:4100 maya@203.0.113.9")
        );
        assert_eq!(over(""), None);
        // A terminal says only that there is one.
        let terminal = |name: &str| (name == "SSH_TTY").then(|| "/dev/pts/1".to_owned());
        assert_eq!(
            forward_command(4100, terminal).as_deref(),
            Some("ssh -L 4100:127.0.0.1:4100 this-machine")
        );
    }
}
