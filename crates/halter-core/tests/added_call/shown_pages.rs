//! Runs sessions whose tool shows the user a page.

use halter_core::added_tool::CallEnding;
use halter_core::event::Entry;
use halter_core::shown_page::{PageKind, PageOpening, ShownPage};

use crate::{Scratch, StandIn, TOKEN, answer, issue, issue_tool, results, run};

#[tokio::test]
async fn a_credential_in_a_pages_title_is_masked_in_the_record() {
    let shown = ShownPage {
        page: "report-1a2b3c4d5e6f".to_owned(),
        version: 2,
        title: format!("Why {TOKEN} failed"),
        kind: PageKind::App,
        opening: PageOpening::OnKey,
    };
    let runner = StandIn::answering([answer(CallEnding::Shown {
        text: format!("Why {TOKEN} failed: version 2."),
        page: Box::new(shown.clone()),
    })]);
    let scratch = Scratch::new();
    let setup = scratch.setup(vec![issue_tool(&runner)]);
    let (lines, _) = run(setup, vec![vec![issue("1")]]).await;

    let pages: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished { page, .. } => page.as_deref(),
            _ => None,
        })
        .collect();
    let [page] = pages[..] else {
        panic!("one page was shown: {pages:?}");
    };
    assert!(page.title.starts_with("Why "), "{page:?}");
    assert!(!page.title.contains(TOKEN), "{page:?}");
    let rest = |page: &ShownPage| (page.page.clone(), page.version, page.opening);
    assert_eq!(rest(page), rest(&shown));
    assert!(!results(&lines)[0].1.contains(TOKEN));
}
