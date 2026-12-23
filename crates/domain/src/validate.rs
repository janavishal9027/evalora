//! Input validation that reports every problem at once, keyed by field.

use std::collections::BTreeMap;

pub type ValidationErrors = BTreeMap<String, String>;

#[derive(Debug, Default)]
pub struct Validator {
    errors: ValidationErrors,
}

impl Validator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `message` for `field` unless `ok`. The first message per field wins.
    pub fn check(&mut self, ok: bool, field: impl Into<String>, message: impl Into<String>) -> &mut Self {
        if !ok {
            self.errors.entry(field.into()).or_insert_with(|| message.into());
        }
        self
    }

    pub fn required(&mut self, value: &str, field: impl Into<String>, max: usize) -> &mut Self {
        let field = field.into();
        self.check(!value.trim().is_empty(), field.clone(), "This is required.");
        self.length(value, field, max)
    }

    pub fn length(&mut self, value: &str, field: impl Into<String>, max: usize) -> &mut Self {
        self.check(value.chars().count() <= max, field, format!("Use {max} characters or fewer."))
    }

    pub fn email(&mut self, value: &str, field: impl Into<String>) -> &mut Self {
        self.check(is_email(value), field, "Enter a valid email address.")
    }

    pub fn password(&mut self, value: &str, field: impl Into<String>) -> &mut Self {
        let length = value.chars().count();
        // Length beats composition rules (NIST SP 800-63B). The upper bound limits hashing cost.
        self.check((10..=200).contains(&length), field, "Use between 10 and 200 characters.")
    }

    pub fn finish(self) -> Result<(), ValidationErrors> {
        if self.errors.is_empty() { Ok(()) } else { Err(self.errors) }
    }
}

/// A practical check: one `@`, a dotted domain and no spaces. Delivery is the real test.
pub fn is_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else { return false };
    value.len() <= 254
        && !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && domain.split('.').all(|label| !label.is_empty())
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"'))
}

/// Emails are compared and stored in this form.
pub fn normalize_email(value: &str) -> String {
    value.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails() {
        for good in ["a@b.co", "first.last+tag@sub.example.com"] {
            assert!(is_email(good), "{good}");
        }
        for bad in ["", "a", "a@b", "@b.co", "a@b..co", "a b@c.co", "a@b@c.co", "x@y.co\r\nBcc: z@y.co"] {
            assert!(!is_email(bad), "{bad:?}");
        }
    }

    #[test]
    fn collects_all_fields_and_keeps_the_first_message() {
        let mut v = Validator::new();
        v.required("", "name", 5).email("nope", "email");
        let errors = v.finish().unwrap_err();
        assert_eq!(errors.len(), 2);
        assert_eq!(errors["name"], "This is required.");
    }
}
