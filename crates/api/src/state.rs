use std::sync::Arc;
use std::time::Duration;

use evalora_code_runner::CodeRunner;
use evalora_database::Db;
use evalora_notify::Mailer;
use evalora_security::{Cipher, JwtKeys};
use evalora_storage::Storage;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};

use crate::live::TurnLocks;
use crate::models::PublicOnlyResolver;
use crate::rate_limit::RateLimiter;
use crate::rooms::Rooms;

#[derive(Debug, Clone)]
pub struct Credentials {
    pub client_id: String,
    pub client_secret: String,
}

/// A STUN or TURN server, in the form browsers expect.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IceServer {
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AppDownloads {
    pub windows: Option<String>,
    pub android: Option<String>,
    pub ios: Option<String>,
}

/// Addresses of Google and GitHub. Tests replace them.
#[derive(Debug, Clone)]
pub struct SignInHosts {
    pub google_authorize: String,
    pub google_token: String,
    pub google_user: String,
    pub github: String,
    pub github_api: String,
}

impl Default for SignInHosts {
    fn default() -> Self {
        Self {
            google_authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            google_token: "https://oauth2.googleapis.com/token".into(),
            google_user: "https://openidconnect.googleapis.com/v1/userinfo".into(),
            github: "https://github.com/login/oauth".into(),
            github_api: "https://api.github.com".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// The server's address. Used in links and OAuth callbacks.
    pub public_url: String,
    /// Where people get the apps. Shown on the pages that links open.
    pub apps: AppDownloads,
    pub google: Option<Credentials>,
    pub github: Option<Credentials>,
    /// Lets organizations point providers at private addresses, such as a local Ollama.
    pub allow_private_ai_hosts: bool,
    /// Read the client address from `X-Forwarded-For`. Only safe behind a proxy that sets it.
    pub trust_proxy: bool,
    pub ice_servers: Vec<IceServer>,
    pub sign_in_hosts: SignInHosts,
    /// Receives messages from the Support page. They are stored either way.
    pub support_email: Option<String>,
}

pub struct Services {
    pub db: Db,
    pub storage: Storage,
    pub mailer: Arc<dyn Mailer>,
    /// False when mail is only written to the log.
    pub email_delivery: bool,
    pub code_runner: Option<Arc<dyn CodeRunner>>,
    pub jwt: JwtKeys,
    pub cipher: Cipher,
}

pub(crate) struct Inner {
    pub services: Services,
    pub config: Config,
    /// For fixed, well-known hosts.
    pub http: reqwest::Client,
    /// For URLs that users type in. It refuses private addresses unless allowed.
    pub custom_http: reqwest::Client,
    /// For web pages that users link to. It never reaches a private address.
    pub page_http: reqwest::Client,
    pub limiter: RateLimiter,
    pub turns: TurnLocks,
    pub rooms: Rooms,
}

#[derive(Clone)]
pub struct AppState(pub(crate) Arc<Inner>);

impl AppState {
    pub fn new(mut config: Config, services: Services) -> Result<Self, reqwest::Error> {
        config.public_url = config.public_url.trim_end_matches('/').to_owned();
        let client = || {
            reqwest::Client::builder()
                .user_agent("evalora")
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(120))
        };
        let mut custom = client().redirect(Policy::none());
        if !config.allow_private_ai_hosts {
            custom = custom.dns_resolver(Arc::new(PublicOnlyResolver));
        }
        Ok(Self(Arc::new(Inner {
            services,
            http: client().build()?,
            custom_http: custom.build()?,
            page_http: client()
                .redirect(Policy::none())
                .dns_resolver(Arc::new(PublicOnlyResolver))
                .no_proxy()
                .build()?,
            config,
            limiter: RateLimiter::default(),
            turns: TurnLocks::default(),
            rooms: Rooms::default(),
        })))
    }

    pub fn db(&self) -> &Db {
        &self.0.services.db
    }

    pub fn config(&self) -> &Config {
        &self.0.config
    }

    pub(crate) fn services(&self) -> &Services {
        &self.0.services
    }

    /// A web address that opens the app. `pages` shows what is behind it.
    pub(crate) fn link(&self, path: &str) -> String {
        format!("{}{path}", self.0.config.public_url)
    }
}
