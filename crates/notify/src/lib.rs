//! Email delivery and message templates.

mod mailer;
pub mod templates;

pub use mailer::{LogMailer, MailError, Mailer, SmtpConfig, SmtpMailer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    pub subject: String,
    pub text: String,
    pub html: String,
}
