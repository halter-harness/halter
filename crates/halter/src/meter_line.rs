//! The meter as text: one line for each model call, and a line of totals.

use halter_core::meter::{CallOutcome, ColdCache, MeterRow};

/// One model call on one line, such as
/// `turn 12  request 48,210  cache 97%  output 1,204  $0.0019  session $0.0231  window 5%`.
///
/// A number the record doesn't have is left out.
pub(crate) fn meter_line(row: &MeterRow) -> String {
    let mut parts = vec![format!("turn {}", row.turn)];
    match row.outcome {
        CallOutcome::Reply => {}
        CallOutcome::Failed => parts.push("failed".to_owned()),
        CallOutcome::Stopped => parts.push("stopped".to_owned()),
        CallOutcome::Review => parts.push("review".to_owned()),
        CallOutcome::Notes => parts.push("notes".to_owned()),
        CallOutcome::Title => parts.push("title".to_owned()),
        CallOutcome::Helper => parts.push("helper".to_owned()),
    }
    match (row.usage, row.request_tokens) {
        (Some(usage), Some(request)) => {
            parts.push(format!("request {}", grouped(request)));
            if let Some(share) = row.cache_read_share {
                let cold = row.cold.map_or_else(String::new, cold_note);
                parts.push(format!("cache {}{cold}", percent(share)));
            }
            parts.push(format!("output {}", grouped(usage.output_tokens)));
        }
        _ => parts.push("tokens not reported".to_owned()),
    }
    if let Some(cost) = row.cost_usd {
        parts.push(format!("${cost:.4}"));
    }
    if let Some(cost) = row.session_cost_usd {
        parts.push(format!("session ${cost:.4}"));
    }
    if let Some(share) = row.window_share {
        parts.push(format!("window {}", percent(share)));
    }
    parts.join("  ") + "\n"
}

/// What every call in `rows` added up to, such as
/// `total  14 calls  request 512,004  output 9,812  $0.0412  1 cold`.
pub(crate) fn totals_line(rows: &[MeterRow]) -> String {
    // The counts come from a provider, so wild ones saturate rather than panic.
    let request = rows
        .iter()
        .filter_map(|row| row.request_tokens)
        .fold(0, u64::saturating_add);
    let output = rows
        .iter()
        .filter_map(|row| row.usage.map(|usage| usage.output_tokens))
        .fold(0, u64::saturating_add);
    let cold = rows.iter().filter(|row| row.cold.is_some()).count();
    let mut parts = vec![
        "total".to_owned(),
        format!("{} calls", rows.len()),
        format!("request {}", grouped(request)),
        format!("output {}", grouped(output)),
    ];
    if let Some(cost) = rows.last().and_then(|row| row.session_cost_usd) {
        parts.push(format!("${cost:.4}"));
    }
    parts.push(format!("{cold} cold"));
    parts.join("  ") + "\n"
}

fn cold_note(cold: ColdCache) -> String {
    if cold.after_clear {
        " COLD (context shortened)".to_owned()
    } else {
        format!(" COLD ({} s after the call before)", cold.pause.as_secs())
    }
}

/// A whole number with a comma between each group of three digits, such as `48,210`.
pub(crate) fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use halter_core::model::Usage;

    use super::*;

    fn row() -> MeterRow {
        MeterRow {
            seq: 9,
            prompt: 1,
            turn: 12,
            outcome: CallOutcome::Reply,
            usage: Some(Usage {
                input_tokens: 1_210,
                cache_read_tokens: 47_000,
                cache_write_tokens: 0,
                output_tokens: 1_204,
            }),
            request_tokens: Some(48_210),
            cache_read_share: Some(0.9749),
            cost_usd: Some(0.0019),
            session_cost_usd: Some(0.0231),
            window_share: Some(0.048),
            cold: None,
        }
    }

    #[test]
    fn a_call_shows_its_tokens_costs_and_window() {
        assert_eq!(
            meter_line(&row()),
            "turn 12  request 48,210  cache 97%  output 1,204  $0.0019  session $0.0231  window 5%\n"
        );
    }

    #[test]
    fn a_cold_call_says_so_with_its_pause() {
        let mut cold = row();
        cold.cache_read_share = Some(0.02);
        cold.cold = Some(ColdCache {
            pause: Duration::from_millis(423_900),
            after_clear: false,
        });
        assert!(
            meter_line(&cold).contains("cache 2% COLD (423 s after the call before)  output"),
            "{}",
            meter_line(&cold)
        );
    }

    #[test]
    fn a_cold_call_after_a_clear_names_the_clear_rather_than_the_pause() {
        let mut cold = row();
        cold.cache_read_share = Some(0.02);
        cold.cold = Some(ColdCache {
            pause: Duration::from_millis(423_900),
            after_clear: true,
        });
        assert!(
            meter_line(&cold).contains("cache 2% COLD (context shortened)  output"),
            "{}",
            meter_line(&cold)
        );
    }

    #[test]
    fn a_failed_call_without_tokens_says_so_and_leaves_out_what_is_missing() {
        let mut failed = row();
        failed.outcome = CallOutcome::Failed;
        failed.usage = None;
        failed.request_tokens = None;
        failed.cache_read_share = None;
        failed.cost_usd = None;
        failed.session_cost_usd = None;
        failed.window_share = None;
        assert_eq!(
            meter_line(&failed),
            "turn 12  failed  tokens not reported\n"
        );
        failed.outcome = CallOutcome::Stopped;
        assert_eq!(
            meter_line(&failed),
            "turn 12  stopped  tokens not reported\n"
        );
    }

    #[test]
    fn a_review_has_a_line_of_its_own() {
        let mut review = row();
        review.outcome = CallOutcome::Review;
        review.window_share = None;
        review.cold = None;
        assert_eq!(
            meter_line(&review),
            "turn 12  review  request 48,210  cache 97%  output 1,204  $0.0019  session $0.0231\n"
        );
    }

    #[test]
    fn a_call_for_notes_has_a_line_of_its_own() {
        let mut notes = row();
        notes.outcome = CallOutcome::Notes;
        assert_eq!(
            meter_line(&notes),
            "turn 12  notes  request 48,210  cache 97%  output 1,204  $0.0019  session $0.0231  \
             window 5%\n"
        );
    }

    #[test]
    fn a_helper_has_a_line_of_its_own() {
        let mut helper = row();
        helper.outcome = CallOutcome::Helper;
        assert!(meter_line(&helper).starts_with("turn 12  helper  request 48,210"));
    }

    #[test]
    fn the_totals_add_up_every_call() {
        let mut second = row();
        second.request_tokens = Some(1_000_000);
        second.session_cost_usd = Some(0.5);
        second.cold = Some(ColdCache {
            pause: Duration::ZERO,
            after_clear: false,
        });
        let mut no_tokens = row();
        no_tokens.usage = None;
        no_tokens.request_tokens = None;
        no_tokens.session_cost_usd = Some(0.5);
        assert_eq!(
            totals_line(&[row(), second, no_tokens]),
            "total  3 calls  request 1,048,210  output 2,408  $0.5000  1 cold\n"
        );
        assert_eq!(
            totals_line(&[]),
            "total  0 calls  request 0  output 0  0 cold\n"
        );
    }

    #[test]
    fn numbers_are_grouped_in_threes() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(123_456_789), "123,456,789");
    }
}
