//! Deterministic scoring. Scores run from 0 to 10; `None` means "not enough evidence".

use crate::api::ChoiceOption;

/// Weighted mean of the scores that exist, rounded to one decimal.
pub fn weighted_mean(scores: impl IntoIterator<Item = (Option<f64>, i32)>) -> Option<f64> {
    let (mut total, mut weights) = (0.0, 0.0);
    for (score, weight) in scores {
        if let Some(score) = score {
            let weight = f64::from(weight.max(0));
            total += score.clamp(0.0, 10.0) * weight;
            weights += weight;
        }
    }
    (weights > 0.0).then(|| round1(total / weights))
}

/// Criteria describe what the team cares about, so they decide the overall score
/// when any could be judged. Otherwise the questions do.
pub fn overall(criteria: &[(Option<f64>, i32)], questions: &[Option<f64>]) -> Option<f64> {
    weighted_mean(criteria.iter().copied())
        .or_else(|| weighted_mean(questions.iter().map(|score| (*score, 1))))
}

/// Grades a choice answer. Wrong picks cancel right ones, so selecting every
/// option scores nothing. `None` when the question has no marked answer.
pub fn grade_choice(options: &[ChoiceOption], selected: &[i32]) -> Option<f64> {
    let correct = options.iter().filter(|option| option.is_correct).count();
    if correct == 0 {
        return None;
    }
    let (mut right, mut wrong) = (0_i32, 0_i32);
    for (index, option) in options.iter().enumerate() {
        if i32::try_from(index).is_ok_and(|index| selected.contains(&index)) {
            if option.is_correct { right += 1 } else { wrong += 1 }
        }
    }
    Some(round1(f64::from((right - wrong).max(0)) / correct as f64 * 10.0))
}

/// Compares program output, ignoring trailing whitespace and blank last lines.
pub fn outputs_match(expected: &str, actual: &str) -> bool {
    fn lines(text: &str) -> Vec<&str> {
        let mut lines: Vec<_> = text.lines().map(str::trim_end).collect();
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        lines
    }
    lines(expected) == lines(actual)
}

pub fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(correct: &[bool]) -> Vec<ChoiceOption> {
        correct.iter().map(|c| ChoiceOption { label: "x".into(), is_correct: *c }).collect()
    }

    #[test]
    fn weights_shift_the_mean_and_missing_scores_are_ignored() {
        assert_eq!(weighted_mean([(Some(8.0), 3), (Some(4.0), 1), (None, 5)]), Some(7.0));
        assert_eq!(weighted_mean([(None, 1)]), None);
    }

    #[test]
    fn overall_prefers_criteria() {
        assert_eq!(overall(&[(Some(6.0), 1)], &[Some(10.0)]), Some(6.0));
        assert_eq!(overall(&[(None, 1)], &[Some(9.0), Some(8.0)]), Some(8.5));
        assert_eq!(overall(&[], &[]), None);
    }

    #[test]
    fn choice_grading() {
        assert_eq!(grade_choice(&options(&[false, true]), &[1]), Some(10.0));
        assert_eq!(grade_choice(&options(&[false, true]), &[0]), Some(0.0));
        assert_eq!(grade_choice(&options(&[true, true, false]), &[0]), Some(5.0));
        assert_eq!(grade_choice(&options(&[true, false]), &[0, 1]), Some(0.0));
        assert_eq!(grade_choice(&options(&[false, false]), &[0]), None);
    }

    #[test]
    fn output_comparison_ignores_trailing_space_only() {
        assert!(outputs_match("4\n", "4  \n\n"));
        assert!(!outputs_match("4", "  4"));
        assert!(!outputs_match("1\n2", "1 2"));
    }
}
