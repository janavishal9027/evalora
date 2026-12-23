use async_trait::async_trait;
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::Email;

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("invalid email address or message: {0}")]
    Invalid(String),
    #[error("SMTP delivery failed: {0}")]
    Smtp(#[from] lettre::transport::smtp::Error),
}

#[async_trait]
pub trait Mailer: Send + Sync {
    /// False when messages do not really reach anyone.
    fn delivers(&self) -> bool {
        true
    }

    async fn send(&self, to: &str, email: &Email) -> Result<(), MailError>;
}

/// Writes messages to the log. For development only: links in them grant access.
pub struct LogMailer;

#[async_trait]
impl Mailer for LogMailer {
    fn delivers(&self) -> bool {
        false
    }

    async fn send(&self, to: &str, email: &Email) -> Result<(), MailError> {
        tracing::info!(
            to,
            subject = email.subject,
            "email not sent (no SMTP server configured):\n{}",
            email.text
        );
        Ok(())
    }
}

#[derive(Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    /// For example `Evalora <no-reply@example.com>`.
    pub from: String,
}

pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    pub fn new(config: SmtpConfig) -> Result<Self, MailError> {
        let from = config.from.parse().map_err(|e| MailError::Invalid(format!("{e}")))?;
        // Port 465 is TLS from the first byte; others upgrade with STARTTLS. Both require TLS.
        let builder = if config.port == 465 {
            AsyncSmtpTransport::<Tokio1Executor>::relay(&config.host)?
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)?
        };
        let mut builder = builder.port(config.port);
        if !config.username.is_empty() {
            builder = builder.credentials(Credentials::new(config.username, config.password));
        }
        Ok(Self { transport: builder.build(), from })
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, to: &str, email: &Email) -> Result<(), MailError> {
        let to: Mailbox = to.parse().map_err(|e| MailError::Invalid(format!("{e}")))?;
        let message = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(&email.subject)
            .multipart(MultiPart::alternative_plain_html(email.text.clone(), email.html.clone()))
            .map_err(|e| MailError::Invalid(e.to_string()))?;
        self.transport.send(message).await?;
        Ok(())
    }
}
