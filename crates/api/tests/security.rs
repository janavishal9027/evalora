//! Attempts to do what should not be possible.
#![allow(clippy::unwrap_used)]

mod support;

use reqwest::Method;
use reqwest::header::{ORIGIN, SET_COOKIE};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{Account, App, question};

const PASSWORD: &str = "correct horse battery";

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn browser_refresh_tokens_stay_out_of_reach(pool: PgPool) {
    let app = App::start(pool).await;
    app.register("Ana").await;
    let login = json!({ "email": "ana@example.com", "password": PASSWORD });
    let response = app.request(Method::POST, "/auth/login", "").json(&login).send().await.unwrap();
    let cookie = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    for part in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/api/v1/auth"] {
        assert!(cookie.contains(part), "{part}");
    }
    let body: Value = response.json().await.unwrap();
    assert!(body.get("refresh_token").is_none(), "scripts must not see it");

    let pair = cookie.split(';').next().unwrap().to_owned();
    let refresh = |origin: Option<&str>| {
        let mut request =
            app.request(Method::POST, "/auth/refresh", "").header("cookie", &pair).json(&json!({}));
        if let Some(origin) = origin {
            request = request.header(ORIGIN, origin);
        }
        // Even when a script claims to be a native client.
        request.header("x-evalora-client", "native").send()
    };
    assert_eq!(refresh(None).await.unwrap().status(), 403);
    assert_eq!(refresh(Some("https://evil.test")).await.unwrap().status(), 403);
    let response = refresh(Some("https://evalora.test")).await.unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.json::<Value>().await.unwrap().get("refresh_token").is_none());
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn native_clients_rotate_tokens_and_sign_out(pool: PgPool) {
    let app = App::start(pool).await;
    app.register("Ana").await;
    let login = json!({ "email": "ana@example.com", "password": PASSWORD });
    let request =
        app.request(Method::POST, "/auth/login", "").header("x-evalora-client", "native").json(&login);
    let first: Value = request.send().await.unwrap().json().await.unwrap();
    let refresh = json!({ "refresh_token": first["refresh_token"] });
    let second = app.post("/auth/refresh", "", refresh).await;
    assert_ne!(first["refresh_token"], second["refresh_token"]);
    let access = second["access_token"].as_str().unwrap();
    assert_eq!(app.get("/me/devices", access).await.as_array().unwrap().len(), 2);
    app.post("/auth/logout", "", json!({ "refresh_token": second["refresh_token"] })).await;
    assert_eq!(app.status(Method::GET, "/me", access, Value::Null).await, 401, "at once, not in 15 minutes");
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

/// An old page must not outlive the files it asks for.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn only_hashed_files_are_cached(pool: PgPool) {
    let folder = std::env::temp_dir().join(format!("evalora-test-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(folder.join("assets")).unwrap();
    std::fs::write(folder.join("index.html"), "<title>Evalora</title>").unwrap();
    std::fs::write(folder.join("assets/app-dxh1.css"), "body{}").unwrap();
    let app = App::start_with(pool, |config, _| config.static_dir = Some(folder.clone())).await;
    let expected = [
        ("/", 200, "no-cache"),
        ("/interviews", 200, "no-cache"),
        ("/assets/app-dxh1.css", 200, "public, max-age=31536000, immutable"),
        ("/assets/app-dxh0.css", 404, "no-cache"),
        ("/api/v1/auth/options", 200, "no-store"),
    ];
    for (path, status, rule) in expected {
        let response = app.http.get(format!("{}{path}", app.url)).send().await.unwrap();
        assert_eq!(response.status().as_u16(), status, "{path}");
        assert_eq!(response.headers()["cache-control"], rule, "{path}");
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
