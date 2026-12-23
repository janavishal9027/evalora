//! Settings from environment variables. `.env.example` documents each one.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use evalora_api::{Config, Credentials, IceServer, Services};
use evalora_code_runner::{CodeRunner, PistonRunner};
use evalora_database::Db;
use evalora_notify::{LogMailer, Mailer, SmtpConfig, SmtpMailer};
use evalora_security::{Cipher, JwtKeys};
use evalora_storage::{S3Config, Storage};

pub struct Settings {
    pub bind: SocketAddr,
    pub api: Config,
}

/// An empty variable counts as unset, which is how Compose passes missing ones.
pub fn text(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
}

fn required(name: &str) -> anyhow::Result<String> {
    text(name).ok_or_else(|| anyhow!("{name} is not set. See .env.example."))
}

fn parsed<T: FromStr>(name: &str, default: T) -> anyhow::Result<T>
where
    T::Err: std::fmt::Display,
{
    match text(name) {
        Some(value) => value.parse().map_err(|error| anyhow!("{name} is not valid: {error}")),
        None => Ok(default),
    }
}

fn credentials(prefix: &str) -> anyhow::Result<Option<Credentials>> {
    let (id, secret) = (format!("{prefix}_CLIENT_ID"), format!("{prefix}_CLIENT_SECRET"));
    match (text(&id), text(&secret)) {
        (Some(client_id), Some(client_secret)) => Ok(Some(Credentials { client_id, client_secret })),
        (None, None) => Ok(None),
        _ => bail!("Set both {id} and {secret}, or neither."),
    }
}

pub fn load() -> anyhow::Result<Settings> {
    let public_url = text("PUBLIC_URL").unwrap_or_else(|| "http://localhost:8080".into());
    let ice_servers: Vec<IceServer> = match text("ICE_SERVERS") {
        Some(json) => serde_json::from_str(&json).context("ICE_SERVERS is not valid JSON")?,
        None => Vec::new(),
    };
    let static_dir = text("STATIC_DIR").map(PathBuf::from);
    if let Some(directory) = &static_dir
        && !directory.join("index.html").is_file()
    {
        bail!("STATIC_DIR has no index.html: {}", directory.display());
    }
    let origins = text("ALLOWED_ORIGINS").unwrap_or_default();
    Ok(Settings {
        bind: parsed("BIND_ADDR", SocketAddr::from(([127, 0, 0, 1], 8080)))?,
        api: Config {
            public_url,
            allowed_origins: origins
                .split(',')
                .map(str::trim)
                .filter(|o| !o.is_empty())
                .map(Into::into)
                .collect(),
            google: credentials("GOOGLE")?,
            github: credentials("GITHUB")?,
            allow_private_ai_hosts: parsed("ALLOW_PRIVATE_AI_HOSTS", false)?,
            trust_proxy: parsed("TRUST_PROXY", false)?,
            ice_servers,
            static_dir,
            support_email: text("SUPPORT_EMAIL"),
        },
    })
}

impl Settings {
    pub async fn connect(&self) -> anyhow::Result<Services> {
        let jwt = JwtKeys::new(required("JWT_SECRET")?.as_bytes())
            .context("JWT_SECRET must be at least 32 characters")?;
        let cipher = Cipher::from_base64(&required("ENCRYPTION_KEY")?)
            .context("ENCRYPTION_KEY must be 32 random bytes in Base64")?;
        let db = Db::connect(&required("DATABASE_URL")?, parsed("DATABASE_MAX_CONNECTIONS", 20)?)
            .await
            .context("could not connect to DATABASE_URL")?;
        let storage = match text("S3_BUCKET") {
            Some(bucket) => Storage::s3(S3Config {
                bucket,
                region: text("S3_REGION").unwrap_or_else(|| "us-east-1".into()),
                endpoint: text("S3_ENDPOINT"),
                access_key_id: required("S3_ACCESS_KEY_ID")?,
                secret_access_key: required("S3_SECRET_ACCESS_KEY")?,
            })?,
            None => {
                let directory = PathBuf::from(text("STORAGE_DIR").unwrap_or_else(|| "data/files".into()));
                std::fs::create_dir_all(&directory)
                    .with_context(|| format!("could not create {}", directory.display()))?;
                Storage::local(&directory)?
            }
        };
        let smtp_host = text("SMTP_HOST");
        let email_delivery = smtp_host.is_some();
        let mailer: Arc<dyn Mailer> = match smtp_host {
            Some(host) => Arc::new(SmtpMailer::new(SmtpConfig {
                host,
                port: parsed("SMTP_PORT", 587)?,
                username: text("SMTP_USERNAME").unwrap_or_default(),
                password: text("SMTP_PASSWORD").unwrap_or_default(),
                from: required("SMTP_FROM")?,
            })?),
            None => {
                tracing::warn!("SMTP_HOST is not set: emails, including sign-in links, go to this log");
                Arc::new(LogMailer)
            }
        };
        let code_runner = match text("PISTON_URL") {
            Some(url) => {
                let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build()?;
                Some(Arc::new(PistonRunner::new(http, &url)) as Arc<dyn CodeRunner>)
            }
            None => None,
        };
        Ok(Services { db, storage, mailer, email_delivery, code_runner, jwt, cipher })
    }
}
