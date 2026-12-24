//! Names background jobs by their numbers, in words that go into a sentence.

/// The jobs with these numbers, as in `job 2` and `jobs 1, 2 and 5`.
pub(crate) fn job_numbers(jobs: &[u32]) -> String {
    let numbers: Vec<String> = jobs.iter().map(u32::to_string).collect();
    match numbers.as_slice() {
        [] => "no job".to_owned(),
        [only] => format!("job {only}"),
        [first @ .., last] => format!("jobs {} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_are_named_as_in_a_sentence() {
        for (jobs, words) in [
            (&[][..], "no job"),
            (&[2], "job 2"),
            (&[1, 2], "jobs 1 and 2"),
            (&[1, 2, 5], "jobs 1, 2 and 5"),
        ] {
            assert_eq!(job_numbers(jobs), words);
        }
    }
}
