use evalora_domain::api::CandidateInput;
use evalora_domain::validate::is_email;

/// Finds a name, email and phone number by pattern. Used when no AI provider is
/// configured, and only as a starting point for the user to check.
pub fn find_contact_details(text: &str) -> CandidateInput {
    let edge = |c: char| !c.is_alphanumeric();
    let email = text.split_whitespace().map(|w| w.trim_matches(edge)).find(|w| is_email(w));
    CandidateInput {
        name: text.lines().take(8).find_map(name).unwrap_or_default(),
        email: email.unwrap_or_default().to_lowercase(),
        phone: text.lines().take(30).find_map(phone).unwrap_or_default(),
        ..Default::default()
    }
}

/// A short line of capitalized words near the top is usually the person's name.
fn name(line: &str) -> Option<String> {
    let line = line.trim();
    let words: Vec<_> = line.split_whitespace().collect();
    let is_heading = ["resume", "curriculum", "vitae", "cv", "profile"]
        .iter()
        .any(|heading| words.iter().any(|word| word.eq_ignore_ascii_case(heading)));
    let looks_right = (2..=4).contains(&words.len())
        && line.chars().all(|c| c.is_alphabetic() || matches!(c, ' ' | '.' | '-' | '\'' | '\u{2019}'))
        && words.iter().all(|word| word.chars().next().is_some_and(char::is_uppercase));
    (looks_right && !is_heading).then(|| line.to_owned())
}

fn phone(line: &str) -> Option<String> {
    let allowed = |c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | ' ' | '.');
    line.split(|c| !allowed(c)).map(|run| run.trim_matches([' ', '-', '.'])).find_map(|run| {
        let digits = run.chars().filter(char::is_ascii_digit).count();
        // Two years joined by a dash ("2019 - 2024") have eight digits but are not a number to call.
        ((10..=15).contains(&digits) || (run.starts_with('+') && (8..=15).contains(&digits)))
            .then(|| run.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_typical_header() {
        let found = find_contact_details(
            "CURRICULUM VITAE\nPriya Raman\nBackend Engineer\n2019 - 2024\n<Priya.R@Example.com> | +91 98765 43210\n",
        );
        assert_eq!(found.name, "Priya Raman");
        assert_eq!(found.email, "priya.r@example.com");
        assert_eq!(found.phone, "+91 98765 43210");
    }

    #[test]
    fn leaves_fields_empty_rather_than_guessing() {
        assert_eq!(find_contact_details("experienced engineer, 2018 - 2024"), CandidateInput::default());
    }
}
