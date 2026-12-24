//! Attempts to do what should not be possible.
#![allow(clippy::unwrap_used)]

mod support;

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use evalora_api::Credentials;
use reqwest::Method;
use reqwest::header::{LOCATION, SET_COOKIE};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Account, App, question, sign_in_provider};
use url::Url;

const PASSWORD: &str = "correct horse battery";

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn devices_rotate_tokens_and_sign_out(pool: PgPool) {
    let app = App::start(pool).await;
    app.register("Ana").await;
    let first =
        app.post("/auth/login", "", json!({ "email": "ana@example.com", "password": PASSWORD })).await;
    let refresh = json!({ "refresh_token": first["refresh_token"] });
    let second = app.post("/auth/refresh", "", refresh).await;
    assert_ne!(first["refresh_token"], second["refresh_token"]);
    let access = second["access_token"].as_str().unwrap();
    assert_eq!(app.get("/me/devices", access).await.as_array().unwrap().len(), 2);
    app.post("/auth/logout", "", json!({ "refresh_token": second["refresh_token"] })).await;
    assert_eq!(app.status(Method::GET, "/me", access, Value::Null).await, 401, "at once, not in 15 minutes");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_browser_sign_in_reaches_only_the_app_that_started_it(pool: PgPool) {
    let provider = sign_in_provider().await;
    let app = App::start_with(pool, |config, _| {
        config.github = Some(Credentials { client_id: "id".into(), client_secret: "secret".into() });
        config.sign_in_hosts.github = format!("{provider}/login");
        config.sign_in_hosts.github_api = provider;
    })
    .await;
    let verifier = "a secret that only this app knows";
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(evalora_security::hash_token(verifier));
    let start = |challenge: &str| {
        app.request(Method::GET, &format!("/auth/oauth/github/start?challenge={challenge}"), "").send()
    };
    assert_eq!(start("").await.unwrap().status(), 400, "not from an app");

    // The browser goes to the provider and comes back with a code.
    let browse = async || {
        let response = start(&challenge).await.unwrap();
        let location = Url::parse(response.headers()[LOCATION].to_str().unwrap()).unwrap();
        let state = location.query_pairs().find(|(name, _)| name == "state").unwrap().1.into_owned();
        let cookie = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
        assert!(cookie.contains("HttpOnly; SameSite=Lax; Secure"), "{cookie}");
        (state, cookie.split(';').next().unwrap().to_owned())
    };
    let back = async |state: String, cookie: String| {
        let path = format!("/auth/oauth/github/callback?code=c&state={state}");
        let response = app.request(Method::GET, &path, "").header("cookie", cookie).send().await.unwrap();
        response.headers()[LOCATION].to_str().unwrap().to_owned()
    };
    let (state, cookie) = browse().await;
    assert_eq!(back("forged".into(), cookie.clone()).await, "https://evalora.test/signed-in?error=oauth");
    assert_eq!(back(state.clone(), String::new()).await, "https://evalora.test/signed-in?error=oauth");
    let link = back(state, cookie).await;
    let code = link.strip_prefix("https://evalora.test/signed-in?code=").unwrap();

    // Someone who made this person sign in for them has another secret.
    let finish = |verifier: &str| json!({ "code": code, "verifier": verifier });
    assert_eq!(app.status(Method::POST, "/auth/oauth/token", "", finish("another secret")).await, 400);
    let tokens = app.post("/auth/oauth/token", "", finish(verifier)).await;
    let me = app.get("/me", tokens["access_token"].as_str().unwrap()).await;
    assert_eq!((&me["email"], &me["email_verified"]), (&json!("ana@example.com"), &json!(true)));
    assert_eq!(app.status(Method::POST, "/auth/oauth/token", "", finish(verifier)).await, 400, "used");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn password_guessing_is_slowed_and_resets_work_once(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let forgot = |email: &str| json!({ "email": email });
    assert_eq!(app.status(Method::POST, "/auth/forgot-password", "", forgot(&ana.email)).await, 204);
    assert_eq!(
        app.status(Method::POST, "/auth/forgot-password", "", forgot("nobody@example.com")).await,
        204
    );
    let link = app.mailed_link(&ana.email, "/reset-password?token=").await;
    let reset = json!({ "token": link.split("token=").nth(1).unwrap(), "password": "a brand new password" });
    assert_eq!(app.status(Method::POST, "/auth/reset-password", "", reset.clone()).await, 204);
    assert_eq!(app.status(Method::POST, "/auth/reset-password", "", reset).await, 400);
    assert_eq!(
        app.status(Method::GET, "/me", &ana.token, Value::Null).await,
        401,
        "other devices are signed out"
    );

    let guess = json!({ "email": ana.email, "password": "wrong password" });
    let mut statuses = Vec::new();
    for _ in 0..12 {
        statuses.push(app.status(Method::POST, "/auth/login", "", guess.clone()).await);
    }
    assert_eq!((statuses[0], *statuses.last().unwrap()), (400, 429));
}

/// Adds someone to Ana's organization through a real invitation.
async fn join(app: &App, owner: &Account, name: &str, role: &str) -> Account {
    let member = app.register(name).await;
    let invite = json!({ "email": member.email, "role": role });
    app.post(&format!("/orgs/{}/invitations", owner.org), &owner.token, invite).await;
    let link = app.mailed_link(&member.email, "/join?token=").await;
    let token = json!({ "token": link.split("token=").nth(1).unwrap() });
    app.post("/team-invitations/accept", &member.token, token).await;
    member
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn outsiders_see_nothing_and_roles_are_enforced(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let interview = app.interview(&ana, json!([question("Q")]), json!({})).await;
    let id = interview["id"].as_str().unwrap();
    let candidate =
        app.post(&format!("/orgs/{}/candidates", ana.org), &ana.token, json!({ "name": "Cam" })).await;
    let start = json!({ "name": "Cam", "channel": "chat" });
    let slug = interview["public_slug"].as_str().unwrap();
    let access = app.post(&format!("/public/interviews/{slug}/sessions"), "", start).await;
    let session = format!("/sessions/{}", access["session_id"].as_str().unwrap());
    let candidate = format!("/candidates/{}", candidate["id"].as_str().unwrap());
    let private = [
        format!("/interviews/{id}"),
        format!("/interviews/{id}/invitations"),
        format!("/interviews/{id}/participants"),
        format!("/orgs/{}/interviews", ana.org),
        format!("/orgs/{}/dashboard", ana.org),
        format!("/orgs/{}/members", ana.org),
        format!("/orgs/{}/ai-providers", ana.org),
        format!("/projects/{}", ana.project),
        candidate.clone(),
        session.clone(),
    ];
    let eve = app.register("Eve").await;
    for path in &private {
        assert_eq!(app.status(Method::GET, path, &eve.token, Value::Null).await, 404, "{path}");
        assert_eq!(app.status(Method::GET, path, "", Value::Null).await, 401, "{path}");
        // A candidate's token opens their own session and nothing else.
        let candidate_token = access["token"].as_str().unwrap();
        assert_eq!(app.status(Method::GET, path, candidate_token, Value::Null).await, 401, "{path}");
    }

    let member = join(&app, &ana, "Mem", "member").await;
    assert_eq!(app.status(Method::GET, &format!("/interviews/{id}"), &member.token, Value::Null).await, 200);
    assert_eq!(app.status(Method::GET, &session, &member.token, Value::Null).await, 403);
    assert_eq!(app.status(Method::GET, &candidate, &member.token, Value::Null).await, 403);
    let people = format!("/interviews/{id}/participants");
    assert_eq!(app.status(Method::GET, &people, &member.token, Value::Null).await, 403);
    let reviewer = join(&app, &ana, "Rev", "reviewer").await;
    assert_eq!(app.status(Method::GET, &session, &reviewer.token, Value::Null).await, 200);
    assert_eq!(
        app.status(Method::DELETE, &format!("/interviews/{id}"), &reviewer.token, Value::Null).await,
        403
    );

    let admin = join(&app, &ana, "Adm", "administrator").await;
    let own = |user: &str| format!("/orgs/{}/members/{user}", ana.org);
    let owner = json!({ "role": "owner" });
    assert_eq!(app.status(Method::PUT, &own(&admin.id), &admin.token, owner).await, 403, "no self-promotion");
    assert_eq!(app.status(Method::DELETE, &own(&ana.id), &admin.token, Value::Null).await, 403);
    assert_eq!(
        app.status(Method::DELETE, &format!("/orgs/{}", ana.org), &admin.token, Value::Null).await,
        403
    );
    let log = app.get(&format!("/orgs/{}/audit-log", ana.org), &admin.token).await;
    assert!(log["items"].as_array().unwrap().iter().any(|entry| entry["action"] == "member.invited"));
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn api_keys_are_confined(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let second = app.post("/orgs", &ana.token, json!({ "name": "Second" })).await;
    let second = second["organizations"][1]["id"].as_str().unwrap().to_owned();
    let keys = format!("/orgs/{}/api-keys", ana.org);
    let created = app.post(&keys, &ana.token, json!({ "name": "CI" })).await;
    let key = created["secret"].as_str().unwrap();
    assert!(key.starts_with("evk_"));
    assert!(!app.get(&keys, &ana.token).await.to_string().contains(key), "shown once");

    app.get(&format!("/orgs/{}/interviews", ana.org), key).await;
    let get = |path: String| {
        let app = &app;
        async move { app.status(Method::GET, &path, key, Value::Null).await }
    };
    assert_eq!(
        get(format!("/orgs/{second}/interviews")).await,
        404,
        "another organization of the same person"
    );
    assert_eq!(app.get("/me", key).await["organizations"].as_array().unwrap().len(), 1);
    assert_eq!(
        app.status(Method::POST, &keys, key, json!({ "name": "More" })).await,
        403,
        "keys cannot mint keys"
    );
    assert_eq!(app.status(Method::DELETE, "/me", key, Value::Null).await, 403);
    let path = format!("{keys}/{}", created["api_key"]["id"].as_str().unwrap());
    app.ok(Method::DELETE, &path, &ana.token, Value::Null).await;
    assert_eq!(get("/me".into()).await, 401);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn provider_keys_are_encrypted_and_never_returned(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let path = format!("/orgs/{}/ai-providers", ana.org);
    let providers = app.get(&path, &ana.token).await;
    assert_eq!(providers[0]["has_api_key"], true);
    assert!(!providers.to_string().contains("sk-secret"));
    let stored: Vec<u8> = sqlx::query_scalar("SELECT api_key_cipher FROM ai_provider_configs")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(!stored.windows(9).any(|window| window == b"sk-secret"));
    let test = format!("{path}/{}/test", providers[0]["id"].as_str().unwrap());
    let result = app.post(&test, &ana.token, Value::Null).await;
    assert_eq!(result["ok"], true, "{result}");
}

/// What is left after `ENCRYPTION_KEY` changes.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn an_unreadable_invitation_can_still_be_withdrawn(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let interview = app.interview(&ana, json!([question("Why?")]), json!({})).await;
    let path = format!("/interviews/{}/invitations", interview["id"].as_str().unwrap());
    for name in ["Noor", "Sam"] {
        let candidate = json!({ "name": name, "email": format!("{name}@example.com") });
        let candidate = app.post(&format!("/orgs/{}/candidates", ana.org), &ana.token, candidate).await;
        let invite = json!({ "candidate_ids": [candidate["id"]], "expires_in_days": 7, "send_email": false });
        app.post(&path, &ana.token, invite).await;
    }
    let broken = "UPDATE candidate_invitations SET token_cipher = 'unreadable'::bytea
                  WHERE candidate_id = (SELECT id FROM candidates WHERE name = 'Noor')";
    sqlx::query(broken).execute(&app.pool).await.unwrap();

    let invitations = app.get(&path, &ana.token).await;
    let of = |name: &str| {
        invitations.as_array().unwrap().iter().find(|row| row["candidate_name"] == name).unwrap().clone()
    };
    assert!(of("Sam")["link"].as_str().unwrap().contains("/invite/"));
    assert_eq!(of("Noor")["link"], "");
    let one = format!("/invitations/{}", of("Noor")["id"].as_str().unwrap());
    assert_eq!(app.status(Method::POST, &format!("{one}/resend"), &ana.token, Value::Null).await, 409);
    assert_eq!(app.status(Method::DELETE, &one, &ana.token, Value::Null).await, 204);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn providers_cannot_reach_internal_addresses(pool: PgPool) {
    let app = App::start_with(pool, |config, _| config.allow_private_ai_hosts = false).await;
    let ana = app.register("Ana").await;
    let path = format!("/orgs/{}/ai-providers", ana.org);
    let provider = |url: &str| json!({ "name": "X", "kind": "openai_compatible", "base_url": url, "chat_model": "m", "is_enabled": true });
    for url in
        ["http://169.254.169.254/v1", "https://127.0.0.1/v1", "https://localhost/v1", &app.provider_url]
    {
        assert_eq!(app.status(Method::POST, &path, &ana.token, provider(url)).await, 422, "{url}");
    }
}

/// The server may allow private addresses for AI providers. Links to pages never get them.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn linked_pages_cannot_be_internal(pool: PgPool) {
    let app = App::start_with(pool, |config, _| config.allow_private_ai_hosts = true).await;
    let ana = app.register("Ana").await;
    let path = format!("/orgs/{}/documents/link", ana.org);
    // The last one looks like a public name, and only resolving it shows where it leads.
    for url in [
        "http://169.254.169.254/latest/meta-data",
        "https://127.0.0.1/",
        "https://localhost/",
        "https://[::1]/",
        "file:///etc/passwd",
        &app.url,
        "https://localhost./",
    ] {
        let (status, body) = app.call(Method::POST, &path, &ana.token, json!({ "url": url })).await;
        assert_eq!(status, 422, "{url}: {body}");
        assert!(body["error"]["fields"]["url"].is_string(), "{url}: {body}");
    }
    let eve = app.register("Eve").await;
    let url = json!({ "url": "https://example.com" });
    assert_eq!(app.status(Method::POST, &path, &eve.token, url).await, 404, "members only");
    let part = reqwest::multipart::Part::bytes(&b"not a pdf"[..]).file_name("job.pdf");
    let form = reqwest::multipart::Form::new().part("file", part);
    let upload = app.request(Method::POST, &format!("/orgs/{}/documents/text", ana.org), &ana.token);
    assert_eq!(upload.multipart(form).send().await.unwrap().status(), 400);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn uploads_imports_and_headers(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let upload = |path: String, name: &'static str, bytes: &'static [u8]| {
        let part = reqwest::multipart::Part::bytes(bytes).file_name(name);
        let form = reqwest::multipart::Form::new().part("file", part);
        app.request(Method::POST, &path, &ana.token).multipart(form).send()
    };
    let csv = b"Name,Email\nCam,cam@example.com\n,missing@example.com\nDup,CAM@example.com\n";
    let response = upload(format!("/orgs/{}/candidates/import", ana.org), "people.csv", csv).await.unwrap();
    let result: Value = response.json().await.unwrap();
    assert_eq!((&result["created"], result["skipped"].as_array().unwrap().len()), (&json!(1), 2), "{result}");
    assert_eq!(result["candidate_ids"].as_array().unwrap().len(), 1);
    let list = app.get(&format!("/orgs/{}/candidates?search=cam", ana.org), &ana.token).await;
    let resume = format!("/candidates/{}/resume", list["items"][0]["id"].as_str().unwrap());
    assert_eq!(upload(resume, "cv.pdf", b"<script>alert(1)</script>").await.unwrap().status(), 400);

    let response = app.request(Method::GET, "/me", &ana.token).send().await.unwrap();
    for (header, value) in
        [("x-content-type-options", "nosniff"), ("x-frame-options", "DENY"), ("cache-control", "no-store")]
    {
        assert_eq!(response.headers()[header], value);
    }
    assert!(response.headers().contains_key("x-request-id"));
    let (status, body) = app.call(Method::GET, "/nope", &ana.token, Value::Null).await;
    assert_eq!((status.as_u16(), &body["error"]["code"]), (404, &json!("not_found")));
    let (status, body) = app.call(Method::POST, "/orgs", &ana.token, json!({ "name": 5 })).await;
    assert_eq!((status.as_u16(), &body["error"]["code"]), (400, &json!("bad_request")));
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn links_open_a_page_that_hands_over_to_the_app(pool: PgPool) {
    let app = App::start_with(pool, |config, _| {
        config.apps.android = Some("https://example.com/evalora.apk".into());
    })
    .await;
    let page = |path: &'static str| {
        let request = app.http.get(format!("{}{path}", app.url)).send();
        async move {
            let response = request.await.unwrap();
            let headers = response.headers().clone();
            (response.status().as_u16(), headers, response.text().await.unwrap())
        }
    };
    let (status, headers, text) = page("/reset-password?token=a%22b").await;
    assert_eq!((status, headers["cache-control"].to_str().unwrap()), (200, "no-store"));
    assert!(headers["content-security-policy"].to_str().unwrap().starts_with("default-src 'none'"));
    let link = "evalora://open?link=https%3A%2F%2Fevalora.test%2Freset-password%3Ftoken%3Da%2522b";
    assert!(text.contains(&format!("href=\"{link}\"")), "{text}");
    assert!(text.contains("https://example.com/evalora.apk") && !text.contains("Evalora for Windows"));
    // Only a sign-in that worked goes back by itself: the app is certainly there.
    assert!(!text.contains("http-equiv"));
    assert!(page("/signed-in?code=x").await.2.contains("http-equiv=\"refresh\""));
    assert!(!page("/signed-in?error=oauth").await.2.contains("http-equiv"));

    assert!(page("/").await.2.contains("<title>This is an Evalora server"));
    assert!(!page("/invite/<script>").await.2.contains("<script"));
    for path in ["/wp-admin", "/index.html", "/api/v1/nope"] {
        assert_eq!(page(path).await.0, 404, "{path}");
    }
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn the_openapi_document_is_complete_and_free_of_billing(pool: PgPool) {
    let app = App::start(pool).await;
    let document = app.get("/openapi.json", "").await;
    let paths = document["paths"].as_object().unwrap();
    assert!(paths.len() > 60, "{}", paths.len());
    for path in ["/auth/login", "/interviews/{id}", "/live/turns", "/practice-sessions", "/answer-bank"] {
        assert!(paths.contains_key(path), "{path}");
    }
    // Every reference resolves.
    let text = document.to_string();
    for reference in text.split("#/components/schemas/").skip(1) {
        let name = reference.split('"').next().unwrap();
        assert!(document["components"]["schemas"].get(name).is_some(), "{name}");
    }
    for word in ["billing", "subscription", "credit balance", "quota", "payment", "upgrade"] {
        assert!(!text.to_lowercase().contains(word), "{word}");
    }
    let list = &document["paths"]["/orgs/{org}/interviews"]["get"]["parameters"];
    assert!(list.as_array().unwrap().iter().any(|p| p["name"] == "status" && p["in"] == "query"), "{list}");
}
