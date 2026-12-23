//! Drives the built web app in a real browser, from registration to a report.
//!
//! Needs Chrome or Edge and a build of the web app:
//!
//! ```text
//! dx build --web --package evalora-web
//! EVALORA_WEB_DIR=target/dx/evalora-web/debug/web/public cargo test -p evalora-api --test browser -- --ignored
//! ```
//!
//! Set `EVALORA_SHOTS` to a folder to keep a picture of every screen.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EnableParams as FetchEnable, EventRequestPaused, RequestPattern,
};
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams, DispatchMouseEventType,
    InsertTextParams, MouseButton,
};
use chromiumoxide::cdp::browser_protocol::log::{EnableParams as LogEnable, EventEntryAdded, LogEntryLevel};
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
use chromiumoxide::cdp::js_protocol::runtime::EventExceptionThrown;
use chromiumoxide::layout::Point;
use chromiumoxide::page::{Page, ScreenshotParams};
use futures::StreamExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{App, question};

/// Finds what a person would point at: by its visible or spoken name.
const FIND: &str = r#"
window.__find = (kind, name) => {
  const clean = (text) => (text ?? "").replace(/\s+/g, " ").trim();
  const seen = (e) => e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden";
  const open = [...document.querySelectorAll("dialog[open]")].at(-1) ?? document;
  const all = (selector) => [...open.querySelectorAll(selector)].filter(seen);
  if (kind === "field") {
    const label = all("label[for]").find((e) => clean(e.textContent) === name);
    if (label) return document.getElementById(label.htmlFor);
    return all("input,textarea,select").find((e) => e.ariaLabel === name || e.placeholder === name);
  }
  const named = (e) => clean(e.ariaLabel) || clean(e.innerText);
  const items = all("button,a,[role=button],summary,label,[role=menuitem]");
  return items.find((e) => named(e) === name) ?? items.find((e) => named(e).startsWith(name)) ?? items.find((e) => named(e).includes(name));
};
true"#;

struct Tab {
    page: Page,
    problems: Arc<Mutex<Vec<String>>>,
    shots: Option<PathBuf>,
}

impl Tab {
    async fn open(browser: &Browser, url: &str) -> Self {
        let page = browser.new_page("about:blank").await.unwrap();
        page.evaluate_on_new_document(FIND).await.unwrap();
        page.execute(LogEnable::default()).await.unwrap();
        let problems = Arc::<Mutex<Vec<String>>>::default();
        let mut logged = page.event_listener::<EventEntryAdded>().await.unwrap();
        let mut thrown = page.event_listener::<EventExceptionThrown>().await.unwrap();
        let (one, two) = (problems.clone(), problems.clone());
        tokio::spawn(async move {
            while let Some(event) = logged.next().await {
                if event.entry.level == LogEntryLevel::Error {
                    let url = event.entry.url.clone().unwrap_or_default();
                    one.lock().unwrap().push(format!("{} {url}", event.entry.text));
                }
            }
        });
        tokio::spawn(async move {
            while let Some(event) = thrown.next().await {
                let details = &event.exception_details;
                let cause = details.exception.as_ref().and_then(|e| e.description.clone());
                two.lock().unwrap().push(format!("{} {}", details.text, cause.unwrap_or_default()));
            }
        });
        let shots = std::env::var_os("EVALORA_SHOTS").map(PathBuf::from);
        let tab = Self { page, problems, shots };
        tab.goto(url).await;
        tab
    }

    async fn goto(&self, url: &str) {
        self.page.goto(url).await.unwrap();
    }

    async fn js(&self, script: &str) -> Value {
        let result = self.page.evaluate(script).await;
        result.ok().and_then(|value| value.value().cloned()).unwrap_or(Value::Null)
    }

    /// Repeats a check until it holds. The app has no fixed timing to wait for.
    async fn until(&self, what: &str, script: &str) -> Value {
        let start = Instant::now();
        loop {
            let value = self.js(script).await;
            if !matches!(value, Value::Null | Value::Bool(false)) {
                return value;
            }
            if start.elapsed() > Duration::from_secs(15) {
                // The thread is named after the test, so tests keep their own pictures.
                let thread = std::thread::current();
                self.shot(&format!("failure-{}", thread.name().unwrap_or("test"))).await;
                let text = self.js("location.pathname + '\\n' + document.body.innerText").await;
                panic!(
                    "waited for {what}\n{}\n{:?}",
                    text.as_str().unwrap_or_default(),
                    self.problems.lock().unwrap()
                );
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }

    async fn see(&self, text: &str) {
        self.until(text, &format!("document.body.innerText.includes({})", json!(text))).await;
    }

    async fn gone(&self, text: &str) {
        self.until(text, &format!("!document.body.innerText.includes({})", json!(text))).await;
    }

    /// Clicks with the mouse, so anything covering the target makes the test fail.
    async fn point(&self, kind: &str, name: &str) {
        let script = format!(
            "(() => {{ const e = __find({}, {}); if (!e || e.disabled) return null;
               e.scrollIntoView({{ block: 'center', behavior: 'instant' }});
               const r = e.getBoundingClientRect(); const [x, y] = [r.x + r.width / 2, r.y + r.height / 2];
               const top = document.elementFromPoint(x, y);
               return top && (e.contains(top) || top.contains(e)) ? [x, y] : null; }})()",
            json!(kind),
            json!(name)
        );
        let at = self.until(name, &script).await;
        let point = Point::new(at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
        self.page.click(point).await.unwrap();
    }

    async fn click(&self, name: &str) {
        self.point("button", name).await;
    }

    async fn fill(&self, field: &str, text: &str) {
        self.point("field", field).await;
        self.js("document.activeElement.select?.()").await;
        self.page.execute(InsertTextParams::new(text)).await.unwrap();
        // Typing goes wherever the focus is, so check that it was this field.
        let script = format!("__find('field', {})?.value === {}", json!(field), json!(text));
        self.until(&format!("the text in {field}"), &script).await;
    }

    async fn enter(&self) {
        for kind in [DispatchKeyEventType::KeyDown, DispatchKeyEventType::KeyUp] {
            let event = DispatchKeyEventParams::builder().r#type(kind).key("Enter").code("Enter");
            let event = event.windows_virtual_key_code(13).build().unwrap();
            self.page.execute(event).await.unwrap();
        }
    }

    async fn choose(&self, field: &str, option: &str) {
        let script = format!(
            "(() => {{ const e = __find('field', {}); const o = [...(e?.options ?? [])].find((o) => o.text === {});
               if (!o) return false; e.value = o.value; e.dispatchEvent(new Event('change', {{ bubbles: true }})); return true; }})()",
            json!(field),
            json!(option)
        );
        self.until(option, &script).await;
    }

    async fn size(&self, width: i64, height: i64) {
        let mobile = width < 600;
        self.page.execute(SetDeviceMetricsOverrideParams::new(width, height, 1.0, mobile)).await.unwrap();
    }

    async fn shot(&self, name: &str) {
        let Some(folder) = &self.shots else { return };
        // Lets fonts and short transitions settle, so pictures are comparable.
        tokio::time::sleep(Duration::from_millis(450)).await;
        std::fs::create_dir_all(folder).unwrap();
        let options = ScreenshotParams::builder().format(CaptureScreenshotFormat::Png).build();
        self.page.save_screenshot(options, folder.join(format!("{name}.png"))).await.unwrap();
    }

    /// Fails when the page scrolls sideways, a common fault on small screens.
    async fn fits(&self, name: &str) {
        let wide =
            self.js("document.documentElement.scrollWidth - document.documentElement.clientWidth").await;
        assert_eq!(wide, json!(0), "{name} is wider than the screen");
    }

    fn no_problems(&self) {
        let problems = self.problems.lock().unwrap();
        // Signed-out visitors have no session to renew, and debug builds look for `dx serve`.
        let expected = ["/auth/refresh", "/_dioxus"];
        let real: Vec<_> =
            problems.iter().filter(|text| !expected.iter().any(|part| text.contains(part))).collect();
        assert!(real.is_empty(), "{real:#?}");
    }
}

async fn start(pool: PgPool) -> (App, Browser) {
    start_with(pool, &[]).await
}

async fn start_with(pool: PgPool, arguments: &[&str]) -> (App, Browser) {
    let folder = PathBuf::from(std::env::var("EVALORA_WEB_DIR").expect("EVALORA_WEB_DIR is not set"));
    let folder = std::env::current_dir().unwrap().join("../..").join(folder);
    let app = App::start_with(pool, |config, url| {
        config.public_url = url.to_owned();
        config.static_dir = Some(folder);
    })
    .await;
    let profile = std::env::temp_dir().join(format!("evalora-chrome-{}", uuid::Uuid::now_v7()));
    let config = BrowserConfig::builder()
        .user_data_dir(profile)
        .window_size(1440, 900)
        .viewport(None)
        .args([
            "use-fake-device-for-media-stream",
            "use-fake-ui-for-media-stream",
            "mute-audio",
            "lang=en-US",
        ])
        .args(arguments.iter().copied())
        .build()
        .unwrap();
    let (browser, mut handler) = Browser::launch(config).await.unwrap();
    tokio::spawn(async move { while handler.next().await.is_some() {} });
    (app, browser)
}

/// Signs in through the form.
async fn sign_in(tab: &Tab, email: &str) {
    tab.fill("Email", email).await;
    tab.fill("Password", "correct horse battery").await;
    tab.click("Sign in").await;
    tab.see("Total Interviews").await;
}

async fn finish(tabs: Vec<Tab>, mut browser: Browser) {
    for tab in tabs {
        tab.no_problems();
    }
    browser.close().await.unwrap();
    let _ = browser.wait().await;
}

/// An unstyled form would jump when the styles arrive, and move from under the mouse.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn nothing_is_drawn_before_the_styles_arrive(pool: PgPool) {
    let (app, browser) = start(pool).await;
    let ana = app.register("Ana").await;
    let tab = Tab::open(&browser, "about:blank").await;
    let mut held = tab.page.event_listener::<EventRequestPaused>().await.unwrap();
    let styles = RequestPattern::builder().url_pattern("*.css").build();
    tab.page.execute(FetchEnable::builder().pattern(styles).build()).await.unwrap();
    let page = tab.page.clone();
    tokio::spawn(async move {
        while let Some(event) = held.next().await {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let _ = page.execute(ContinueRequestParams::new(event.request_id.clone())).await;
        }
    });
    tab.goto(&app.url).await;
    let drawn = "performance.getEntriesByName('first-contentful-paint')[0]?.startTime";
    let drawn = tab.until("the first drawing", drawn).await.as_f64().unwrap();
    let styled = "performance.getEntriesByType('resource').find((e) => e.name.endsWith('.css'))?.responseEnd";
    let styled = tab.until("the styles", styled).await.as_f64().unwrap();
    assert!(drawn >= styled, "drawn after {drawn} ms, but styled after {styled} ms");
    sign_in(&tab, &ana.email).await;
    finish(vec![tab], browser).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn from_registration_to_a_report_and_practice(pool: PgPool) {
    let (app, browser) = start(pool).await;
    let tab = Tab::open(&browser, &app.url).await;

    // Registration, and the first look at an empty workspace.
    tab.see("Sign in").await;
    tab.shot("01-login").await;
    tab.click("Create an account").await;
    tab.fill("Name", "Ana Silva").await;
    tab.fill("Email", "ana@example.com").await;
    tab.fill("Password", "correct horse battery").await;
    tab.shot("02-register").await;
    tab.click("Create account").await;
    tab.see("Total Interviews").await;
    tab.shot("03-dashboard-empty").await;

    // Signing out and in again.
    tab.goto(&format!("{}/profile", app.url)).await;
    tab.click("Sign out").await;
    sign_in(&tab, "ana@example.com").await;

    // Connect a provider. The key never comes back.
    tab.goto(&format!("{}/settings?tab=ai", app.url)).await;
    tab.click("Add provider").await;
    tab.choose("Provider", "OpenAI-compatible").await;
    tab.fill("Address", &app.provider_url).await;
    tab.fill("API key", "sk-secret").await;
    tab.fill("Chat model", "test").await;
    tab.fill("Speech to text", "stt").await;
    tab.fill("Text to speech", "tts").await;
    tab.shot("04-provider-form").await;
    tab.click("Save provider").await;
    tab.see("Key saved").await;
    assert_eq!(tab.js("document.documentElement.outerHTML.includes('sk-secret')").await, json!(false));

    // Describe an interview, review what the AI wrote, and publish it.
    tab.click("New Interview").await;
    tab.fill("Description", "A Java backend developer who knows Kafka").await;
    tab.shot("05-new-interview").await;
    tab.click("Generate interview").await;
    tab.see("Not saved yet.").await;
    tab.shot("06-generated").await;
    tab.click("Create interview").await;
    tab.click("Publish").await;
    tab.see("Published").await;
    tab.shot("07-interview").await;

    // Invite a candidate, who gets a personal link by email.
    tab.click("Candidates").await;
    tab.click("Invite candidates").await;
    tab.fill("New candidate", "Cam Reyes").await;
    tab.fill("Email", "cam@example.com").await;
    tab.click("Add").await;
    tab.shot("08-invite").await;
    tab.click("Invite 1").await;
    tab.see("Invited 1 candidate.").await;
    let link = app.mailed_link("cam@example.com", "/invite/").await;

    // The candidate takes the interview in a tab of their own.
    let candidate = Tab::open(&browser, &link).await;
    candidate.see("Cam Reyes").await;
    candidate.shot("09-start").await;
    candidate.click("Start interview").await;
    candidate.see("Describe a Kafka consumer you built.").await;
    candidate.fill("Your message", "I committed offsets manually after each batch.").await;
    candidate.shot("10-chat").await;
    candidate.click("Send").await;
    candidate.see("Design an order service.").await;
    draw(&candidate).await;
    candidate.fill("Label", "Orders").await;
    candidate.enter().await;
    candidate.see("Saved").await;
    candidate.shot("11-whiteboard").await;
    // A reload keeps the interview and the drawing.
    candidate.goto(&format!("{}/live", app.url)).await;
    candidate
        .until(
            "the drawing",
            "[...document.querySelectorAll('svg text')].some((e) => e.textContent.includes('Orders'))",
        )
        .await;
    candidate.click("Submit answer").await;
    candidate.click("Finish interview").await;
    candidate.see("Your interview is complete.").await;
    candidate.shot("12-finished").await;

    // The report, with quotes checked against the transcript, and a human decision.
    evalora_api::work_once(&app.state).await;
    tab.click("Sessions").await;
    tab.click("Cam Reyes").await;
    tab.see("Your team's decision").await;
    tab.see("committed offsets manually").await;
    tab.gone("made up quote").await;
    tab.shot("13-report").await;
    tab.choose("Decision", "Advance").await;
    tab.click("Record decision").await;
    tab.see("Decision recorded.").await;

    // Practise with the same interview.
    tab.click("Practices").await;
    tab.click("Start practice").await;
    tab.click("Java Backend Developer").await;
    tab.click("Start").await;
    tab.fill("Your answer", "I built a consumer for payments.").await;
    tab.click("Get feedback").await;
    tab.see("Good start").await;
    tab.click("Show a suggested answer").await;
    tab.see("At [company] I led").await;
    tab.shot("14-practice").await;

    finish(vec![tab, candidate], browser).await;
}

/// Drags out a rectangle on the whiteboard.
async fn draw(tab: &Tab) {
    let board = tab
        .until(
            "the whiteboard",
            "(() => { const e = document.querySelector('svg.cursor-crosshair'); if (!e) return null;
                e.scrollIntoView({ block: 'center', behavior: 'instant' });
                const r = e.getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()",
        )
        .await;
    let [x, y, width, height] = [0, 1, 2, 3].map(|index| board[index].as_f64().unwrap());
    let at = |fx: f64, fy: f64| Point::new(x + width * fx, y + height * fy);
    let mouse = |kind: DispatchMouseEventType, point: Point| {
        let event = DispatchMouseEventParams::builder().r#type(kind).x(point.x).y(point.y);
        event.button(MouseButton::Left).buttons(1).click_count(1).build().unwrap()
    };
    tab.page.execute(mouse(DispatchMouseEventType::MousePressed, at(0.2, 0.2))).await.unwrap();
    for step in 1..=5 {
        let share = 0.2 + 0.06 * f64::from(step);
        tab.page.execute(mouse(DispatchMouseEventType::MouseMoved, at(share, share))).await.unwrap();
    }
    tab.page.execute(mouse(DispatchMouseEventType::MouseReleased, at(0.5, 0.5))).await.unwrap();
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn a_recorded_video_interview_with_an_observer(pool: PgPool) {
    let (app, browser) = start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let questions = json!([
        { "kind": "coding", "difficulty": "easy", "text": "Echo the input", "starter_language": "python",
          "starter_code": "print(input())", "test_cases": [{ "input": "1", "expected_output": "1" }] },
        { "kind": "multiple_choice", "difficulty": "easy", "text": "Pick the queues",
          "options": [{ "label": "Kafka", "is_correct": true }, { "label": "Postgres" }] },
    ]);
    let settings = json!({ "integrity_enabled": true, "recording_enabled": true });
    let interview = app.interview(&ana, questions, settings).await;
    let link = format!("{}/i/{}", app.url, interview["public_slug"].as_str().unwrap());

    // Consent comes first, and the page says what is recorded.
    let candidate = Tab::open(&browser, &link).await;
    candidate.fill("Your name", "Cam").await;
    candidate.click("Video").await;
    candidate.see("Your camera and microphone are recorded.").await;
    assert_eq!(candidate.js("__find('button', 'Start interview').disabled").await, json!(true));
    candidate.click("I understand and agree to this monitoring.").await;
    candidate.shot("20-consent").await;
    candidate.click("Start interview").await;
    candidate.see("Microphone: ready").await;
    candidate.see("Camera: ready").await;
    candidate.shot("21-lobby").await;
    candidate.click("Join interview").await;
    candidate.see("Echo the input").await;
    candidate.see("Recording").await;

    // Monaco runs in a sandboxed frame. Code goes to the sandbox, not to this server.
    candidate
        .until(
            "the code editor",
            "document.querySelector('iframe[title=\"Code editor\"]')?.sandbox.value === 'allow-scripts'",
        )
        .await;
    candidate.click("Run code").await;
    candidate.see("1 of 1 test cases passed").await;
    candidate.shot("22-video-coding").await;

    // Someone from the team watches, and the candidate is told.
    let tab = Tab::open(&browser, &app.url).await;
    sign_in(&tab, &ana.email).await;
    tab.click("Sessions").await;
    tab.click("Cam").await;
    tab.click("Watch live").await;
    candidate.see("The team is watching").await;
    tab.until(
        "the candidate's camera",
        "[...document.querySelectorAll('video')].some((v) => v.videoWidth > 0 && !v.paused)",
    )
    .await;
    tab.shot("23-observer").await;

    candidate.click("Skip question").await;
    candidate.see("Pick the queues").await;
    candidate.click("Kafka").await;
    candidate.see("Saved").await;
    candidate.shot("24-video-choice").await;
    candidate.click("End").await;
    candidate.click("End interview").await;
    candidate.see("Your interview is complete.").await;
    candidate.see("You can close this page.").await;

    // The recording's last piece was stored after the interview ended.
    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    let detail =
        app.get(&format!("/sessions/{}", sessions["items"][0]["id"].as_str().unwrap()), &ana.token).await;
    assert_eq!(detail["recordings"][0]["kind"], "video", "{detail}");
    assert_eq!(detail["answers"].as_array().unwrap().len(), 2);
    tab.goto(&format!("{}/sessions/{}", app.url, sessions["items"][0]["id"].as_str().unwrap())).await;
    tab.click("Part 1").await;
    tab.until("playback", "[...document.querySelectorAll('video')].some((v) => v.currentTime > 0)").await;
    tab.shot("25-recording").await;
    finish(vec![tab, candidate], browser).await;
}

/// What Chrome's fake microphone hears, over and over: two seconds of something
/// like a voice, and enough quiet around it to end an answer.
fn spoken_answer() -> PathBuf {
    let rate = evalora_voice_engine::SAMPLE_RATE;
    let sample = |i: u32| {
        let time = i as f32 / rate as f32;
        if !(2.0..4.0).contains(&time) {
            return 0;
        }
        let voice: f32 = (1..=12).map(|n| (time * 140.0 * n as f32 * TAU).sin() / n as f32).sum();
        let syllables = 0.6 + 0.4 * (time * 4.0 * TAU).sin();
        (voice * syllables * 9000.0) as i16
    };
    let samples: Vec<i16> = (0..rate * 8).map(sample).collect();
    let file = std::env::temp_dir().join(format!("evalora-test-{}.wav", uuid::Uuid::now_v7()));
    std::fs::write(&file, evalora_voice_engine::to_wav(&samples, rate)).unwrap();
    file
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn a_spoken_answer_moves_the_interview_on(pool: PgPool) {
    let microphone = format!("use-file-for-fake-audio-capture={}", spoken_answer().display());
    let (app, browser) = start_with(pool, &[microphone.as_str()]).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let questions = json!([question("Describe a consumer you built."), question("What would you change?")]);
    let interview = app.interview(&ana, questions, json!({})).await;

    let link = format!("{}/i/{}", app.url, interview["public_slug"].as_str().unwrap());
    let candidate = Tab::open(&browser, &link).await;
    candidate.fill("Your name", "Cam").await;
    candidate.click("Voice").await;
    candidate.click("Start interview").await;
    candidate.see("Microphone: ready").await;
    candidate.click("Join interview").await;
    candidate.see("Describe a consumer you built.").await;
    // Nothing is typed or clicked from here on.
    candidate.see("I committed offsets manually.").await;
    candidate.see("What would you change?").await;
    candidate.shot("26-voice").await;

    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    let path = format!("/sessions/{}", sessions["items"][0]["id"].as_str().unwrap());
    let messages = app.get(&path, &ana.token).await["messages"].clone();
    assert!(messages.as_array().unwrap().iter().any(|m| m["source"] == "voice"), "{messages}");
    finish(vec![candidate], browser).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn every_screen_works_in_the_dark_theme(pool: PgPool) {
    every_screen(pool, "dark", 1440, 900).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn every_screen_works_in_the_light_theme(pool: PgPool) {
    every_screen(pool, "light", 1440, 900).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs a browser and a web build"]
async fn every_screen_fits_on_a_phone(pool: PgPool) {
    every_screen(pool, "dark", 390, 844).await;
}

async fn every_screen(pool: PgPool, theme: &str, width: i64, height: i64) {
    let (app, browser) = start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let questions = json!([question("Describe a consumer you built."), question("What would you change?")]);
    let interview = app.interview(&ana, questions, json!({})).await;
    let id = interview["id"].as_str().unwrap();
    for name in ["Cam Reyes", "Noor Haddad", "Jo Lind"] {
        let sessions = format!("/public/interviews/{}/sessions", interview["public_slug"].as_str().unwrap());
        let access = app.post(&sessions, "", json!({ "name": name, "channel": "chat" })).await;
        let session = access["token"].as_str().unwrap();
        app.post("/live/turns", session, json!({})).await;
        app.post("/live/turns", session, json!({ "content": "I committed offsets manually." })).await;
        if name != "Jo Lind" {
            app.post("/live/complete", session, Value::Null).await;
        }
    }
    evalora_api::work_once(&app.state).await;
    let candidate =
        json!({ "name": "Noor Haddad", "email": "noor@example.com", "skills": ["Kafka", "Rust"] });
    let person = app.post(&format!("/orgs/{}/candidates", ana.org), &ana.token, candidate).await;
    let answer = json!({ "question_text": "Why this company?", "answer_text": "The product.", "category": "Motivation" });
    app.post("/answer-bank", &ana.token, answer).await;
    let library = json!({ "kind": "scenario", "difficulty": "hard", "text": "A deploy fails at night. What do you do?" });
    app.post(&format!("/orgs/{}/questions", ana.org), &ana.token, library).await;
    let practice = json!({ "interview_id": id, "channel": "chat" });
    let practice = app.post("/practice-sessions", &ana.token, practice).await;
    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    let session = sessions["items"].as_array().unwrap().iter().find(|s| s["status"] == "completed").unwrap();

    let path = |kind: &str, id: &Value| format!("{kind}/{}", id.as_str().unwrap());
    let screens = [
        ("dashboard", "/dashboard".to_owned(), "Total Interviews"),
        ("interviews", "/interviews".into(), "Backend"),
        ("new-interview", "/interviews/new".into(), "Generate interview"),
        ("interview", format!("/interviews/{id}"), "Add question"),
        ("interview-settings", format!("/interviews/{id}?tab=settings"), "Interview language"),
        ("sessions", "/sessions".into(), "Cam Reyes"),
        ("candidates", "/sessions?tab=candidates".into(), "Noor Haddad"),
        ("session", path("/sessions", &session["id"]), "Your team's decision"),
        ("candidate", path("/candidates", &person["id"]), "Noor Haddad"),
        ("practices", "/practices".into(), "In progress"),
        ("practice", path("/practices", &practice["summary"]["id"]), "Suggested answer"),
        ("questions", "/questions".into(), "A deploy fails at night"),
        ("answers", "/answers".into(), "Why this company?"),
        ("projects", "/projects".into(), "Open interviews"),
        ("settings-project", "/settings".into(), "Choose a project"),
        ("settings-organization", "/settings?tab=organization".into(), "Invite people"),
        ("settings-ai", "/settings?tab=ai".into(), "Key saved"),
        ("settings-keys", "/settings?tab=keys".into(), "Create key"),
        ("settings-audit", "/settings?tab=audit".into(), "Interview created"),
        ("support", "/support".into(), "Common questions"),
        ("profile", "/profile".into(), "Signed-in devices"),
    ];
    let tab = Tab::open(&browser, &app.url).await;
    sign_in(&tab, &ana.email).await;
    tab.size(width, height).await;
    let profile = json!({ "name": "Ana", "headline": "", "theme": theme });
    app.put("/me", &ana.token, profile).await;
    for (name, path, text) in &screens {
        tab.goto(&format!("{}{path}", app.url)).await;
        tab.see(text).await;
        tab.shot(&format!("{theme}-{width}-{name}")).await;
        tab.fits(name).await;
    }
    finish(vec![tab], browser).await;
}
