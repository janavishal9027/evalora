//! Drives the real Windows app, from registration to a report.
//!
//! Every "tab" is a program of its own with an empty data folder, steered through
//! WebView2's debugging port. Windows open on the screen while the tests run.
//!
//! ```text
//! dx build --desktop --package evalora-desktop
//! EVALORA_APP=target/dx/evalora/debug/windows/app/evalora.exe cargo test -p evalora-api --test windows_app -- --ignored
//! ```
//!
//! Set `EVALORA_SHOTS` to a folder to keep a picture of every screen.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chromiumoxide::browser::Browser;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetDeviceMetricsOverrideParams, SetFocusEmulationEnabledParams,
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
use evalora_api::Credentials;
use futures::StreamExt;
use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{App, question, sign_in_provider};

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
  const items = all("button,a,[role=button],summary,label,[role=menuitem],input[type=radio],input[type=checkbox]");
  return items.find((e) => named(e) === name) ?? items.find((e) => named(e).startsWith(name)) ?? items.find((e) => named(e).includes(name));
};
true"#;

/// Windows 11 refuses about one in 16,000 of the web view's connections: it picks port 65535
/// for them, which never works (<https://crbug.com/572515601>). The app connects again by
/// itself, and the tests only get further when it has.
const PORT_REFUSED: &str = "net::ERR_NO_BUFFER_SPACE";

/// One running program and the page in its window.
struct Tab {
    page: Page,
    problems: Arc<Mutex<Vec<String>>>,
    shots: Option<PathBuf>,
    folder: PathBuf,
    program: Child,
    _browser: Browser,
}

/// Lets the tests control the app's web view, and gives it a camera and microphone.
fn switches(arguments: &[&str]) -> String {
    let switches = [
        "--remote-debugging-port=0",
        "--use-fake-device-for-media-stream",
        "--use-fake-ui-for-media-stream",
        "--mute-audio",
        "--lang=en-US",
        // Windows of other tests may cover this one.
        "--disable-backgrounding-occluded-windows",
    ];
    [switches.as_slice(), arguments].concat().join(" ")
}

/// The app with its own data folder, so programs don't share a sign-in or a window.
fn program(folder: &Path, arguments: &[&str]) -> Command {
    let app = PathBuf::from(std::env::var("EVALORA_APP").expect("EVALORA_APP is not set"));
    let mut command = Command::new(std::env::current_dir().unwrap().join("../..").join(app));
    command.env("LOCALAPPDATA", folder).env("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", switches(arguments));
    // With this, which `cargo test` sets, the app looks for its files in the source folder.
    command.env_remove("CARGO_MANIFEST_DIR");
    command
}

/// One app at a time reads its switches from the policy below.
static POLICY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// WebView2 ignores the variable in `program` when the app runs as administrator, as everything
/// does on GitHub's machines. It still follows this policy, which counts for the whole computer,
/// so only CI asks for it.
fn set_policy(arguments: &[&str]) {
    let key = r"HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments";
    let switches = switches(arguments);
    assert!(switches.len() < 260, "WebView2 ignores a longer policy: {switches}");
    let add = ["add", key, "/v", "evalora.exe", "/t", "REG_SZ", "/d", &switches, "/f"];
    let output = Command::new("reg").args(add).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

impl Tab {
    /// Starts the app with a link, the way Windows does.
    async fn open(link: &str) -> Self {
        Self::open_with(link, &[]).await
    }

    async fn open_with(link: &str, arguments: &[&str]) -> Self {
        let folder = std::env::temp_dir().join(format!("evalora-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&folder).unwrap();
        Self::start(folder, link, arguments).await
    }

    async fn start(folder: PathBuf, link: &str, arguments: &[&str]) -> Self {
        let marker = folder.join("Evalora/EBWebView/DevToolsActivePort");
        let _ = std::fs::remove_file(&marker);
        let reading = POLICY.lock().await;
        if std::env::var_os("EVALORA_ADMINISTRATOR").is_some() {
            set_policy(arguments);
        }
        let mut program = program(&folder, arguments).arg(link).spawn().unwrap();
        let start = Instant::now();
        let address = loop {
            // The web view writes its port and the path of its socket here.
            let text = std::fs::read_to_string(&marker).unwrap_or_default();
            if let Some((port, path)) = text.split_once('\n') {
                break format!("ws://127.0.0.1:{port}{}", path.trim());
            }
            if start.elapsed() > PATIENCE {
                let ended = program.try_wait().unwrap();
                let _ = program.kill();
                let started = marker.parent().is_some_and(Path::exists);
                panic!("no way to control the app. It ended: {ended:?}. It started a web view: {started}");
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        };
        drop(reading);
        // This also finds the page. `fetch_targets` would connect to it a second time, and
        // the page then sometimes never answers.
        let (browser, mut handler) = Browser::connect(address).await.unwrap();
        tokio::spawn(async move { while handler.next().await.is_some() {} });
        let start = Instant::now();
        let page = loop {
            if let Some(page) = first_page(&browser).await {
                break page;
            }
            assert!(start.elapsed() < PATIENCE, "the app drew nothing");
            tokio::time::sleep(Duration::from_millis(60)).await;
        };
        page.evaluate(FIND).await.unwrap();
        let problems = Arc::<Mutex<Vec<String>>>::default();
        let mut logged = page.event_listener::<EventEntryAdded>().await.unwrap();
        let mut thrown = page.event_listener::<EventExceptionThrown>().await.unwrap();
        let (one, two) = (problems.clone(), problems.clone());
        tokio::spawn(async move {
            while let Some(event) = logged.next().await {
                if event.entry.level == LogEntryLevel::Error && !event.entry.text.contains(PORT_REFUSED) {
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
        page.execute(LogEnable::default()).await.unwrap();
        let shots = std::env::var_os("EVALORA_SHOTS").map(PathBuf::from);
        let tab = Self { page, problems, shots, folder, program, _browser: browser };
        tab.size(1440, 900).await;
        tab.until("the app's fonts", "document.fonts.size > 0 && document.fonts.check('16px Inter')").await;
        assert_eq!(
            tab.js("getComputedStyle(document.body).marginTop").await,
            "0px",
            "the styles are missing"
        );
        tab
    }

    /// Follows a link in the open app. Starting the program again would do the
    /// same, but bring its window to the front each time.
    async fn goto(&self, link: &str) {
        self.js(&format!("dispatchEvent(new CustomEvent('evalora-link', {{ detail: {} }}))", json!(link)))
            .await;
    }

    /// Closes the window like a person would, and waits until the program has ended.
    async fn close(mut self) -> PathBuf {
        let id = self.program.id().to_string();
        assert!(Command::new("taskkill").args(["/PID", &id]).output().unwrap().status.success());
        wait("the app to close", || self.program.try_wait().unwrap()).await;
        std::mem::take(&mut self.folder)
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
            if start.elapsed() > PATIENCE {
                // The thread is named after the test, so tests keep their own pictures.
                let thread = std::thread::current();
                self.shot(&format!("failure-{}", thread.name().unwrap_or("test"))).await;
                let text = self.js("document.body.innerText").await;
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
    /// Waits until the target stands still: the app answers the previous click a
    /// moment later, and that can move the rest of the page.
    async fn point(&self, kind: &str, name: &str) {
        let script = format!(
            "(async () => {{ const e = __find({}, {}); if (!e || e.disabled) return null;
               e.scrollIntoView({{ block: 'center', behavior: 'instant' }});
               const middle = () => {{ const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }};
               const [x, y] = middle();
               await new Promise((done) => setTimeout(done, 80));
               const [a, b] = middle(); const top = document.elementFromPoint(a, b);
               return x === a && y === b && top && (e.contains(top) || top.contains(e)) ? [x, y] : null; }})()",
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
        // Typing goes wherever the focus is, so check that it was this field. The app
        // writes the value back a moment later, so it also has to stay.
        let script = format!(
            "new Promise((done) => {{ const held = () => __find('field', {})?.value === {};
               if (!held()) return done(false); setTimeout(() => done(held()), 80); }})",
            json!(field),
            json!(text)
        );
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
        assert!(problems.is_empty(), "{problems:#?}");
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        // A failed test must not leave its windows open.
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

const PATIENCE: Duration = Duration::from_secs(20);

async fn wait<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(start.elapsed() < PATIENCE, "waited for {what}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

/// The app's page, once it has drawn something.
async fn first_page(browser: &Browser) -> Option<Page> {
    for page in browser.pages().await.ok()? {
        let drawn = page.evaluate("document.querySelector('#main')?.childElementCount > 0").await;
        if drawn.is_ok_and(|drawn| drawn.value() == Some(&json!(true))) {
            return Some(page);
        }
    }
    None
}

/// The server, whose emails link to its real address.
async fn start(pool: PgPool) -> App {
    App::start_with(pool, |config, url| config.public_url = url.to_owned()).await
}

/// Signs in through the form.
async fn sign_in(tab: &Tab, email: &str) {
    tab.fill("Email", email).await;
    tab.fill("Password", "correct horse battery").await;
    tab.click("Sign in").await;
    tab.see("Total Interviews").await;
}

async fn finish(tabs: Vec<Tab>) {
    for tab in tabs {
        tab.no_problems();
        let folder = tab.close().await;
        // The web view may still hold a file for a moment. A leftover does no harm.
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// An unstyled form would jump when the styles arrive, and move from under the mouse.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn starting_again_keeps_the_sign_in_and_the_window(pool: PgPool) {
    let app = start(pool).await;
    let ana = app.register("Ana").await;
    let tab = Tab::open(&app.url).await;
    let drawn = "performance.getEntriesByName('first-contentful-paint')[0]?.startTime";
    let drawn = tab.until("the first drawing", drawn).await.as_f64().unwrap();
    let styled = "performance.getEntriesByType('resource').find((e) => e.name.endsWith('.css'))?.responseEnd";
    let styled = tab.until("the styles", styled).await.as_f64().unwrap();
    assert!(drawn >= styled, "drawn after {drawn} ms, but styled after {styled} ms");
    sign_in(&tab, &ana.email).await;
    tab.no_problems();

    // The next start needs neither the server's address nor the password.
    let folder = tab.close().await;
    let tab = Tab::start(folder, "", &[]).await;
    tab.see("Total Interviews").await;

    // While a window is open, another start only passes its link on.
    let link = format!("evalora://open?link={}%2Fprofile", app.url.replace(':', "%3A").replace('/', "%2F"));
    let mut second = program(&tab.folder, &[]).arg(link).spawn().unwrap();
    assert!(wait("the second start to end", || second.try_wait().unwrap()).await.success());
    tab.see("Signed-in devices").await;
    tab.see("Evalora on Windows").await;
    tab.click("Back").await;
    tab.see("Total Interviews").await;

    // A link to another server is followed only after a warning.
    tab.goto("https://elsewhere.example/dashboard").await;
    tab.see("Open another Evalora server?").await;
    tab.click("Cancel").await;
    tab.see("Total Interviews").await;
    finish(vec![tab]).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn a_sign_in_in_the_browser_returns_to_the_app(pool: PgPool) {
    let provider = sign_in_provider().await;
    let app = App::start_with(pool, |config, url| {
        config.public_url = url.to_owned();
        config.github = Some(Credentials { client_id: "id".into(), client_secret: "secret".into() });
        config.sign_in_hosts.github = format!("{provider}/login");
        config.sign_in_hosts.github_api = provider;
    })
    .await;
    let tab = Tab::open(&app.url).await;
    // Keeps the address that the app opens, instead of starting a real browser.
    tab.js("const view = window.chrome.webview, send = view.postMessage.bind(view);
         view.postMessage = (text) => { const message = typeof text === 'string' ? JSON.parse(text) : text;
           if (message.method === 'browser_open') window.__opened = message.params.href; else send(text); }")
        .await;
    tab.click("Continue with GitHub").await;
    tab.see("Finish in your browser").await;
    let start = tab.until("the browser's address", "window.__opened").await;

    // What the browser does with it. The provider sends it back with a code.
    let response = app.http.get(start.as_str().unwrap()).send().await.unwrap();
    let state = response.headers()[LOCATION].to_str().unwrap().split("state=").nth(1).unwrap().to_owned();
    let state = state.split('&').next().unwrap();
    let cookie = response.headers()[SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let back = format!("{}/api/v1/auth/oauth/github/callback?code=c&state={state}", app.url);
    let response = app.http.get(back).header(COOKIE, cookie).send().await.unwrap();
    let link = response.headers()[LOCATION].to_str().unwrap().to_owned();
    tab.goto(&link).await;
    tab.see("Total Interviews").await;
    // The same link does nothing the second time, except saying so.
    tab.goto("https://elsewhere.example/signed-in?error=oauth").await;
    tab.click("Cancel").await;
    finish(vec![tab]).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn from_registration_to_a_report_and_practice(pool: PgPool) {
    let app = start(pool).await;
    let tab = Tab::open(&app.url).await;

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

    // Describe an interview, refine what the AI wrote, and accept it.
    tab.click("New Interview").await;
    tab.click("Tech Hiring").await;
    tab.shot("05-new-interview").await;
    tab.fill("What kind of interview do you need?", "A Java backend developer who knows Kafka").await;
    tab.click("Generate Interview").await;
    tab.see("Assessment Criteria (1)").await;
    tab.shot("06-generated").await;
    tab.fill("What to change", "Make the questions harder").await;
    tab.click("Refine Questions").await;
    tab.see("Questions updated.").await;
    assert_eq!(app.prompts.lock().unwrap().len(), 2);
    tab.click("Edit question 2").await;
    tab.fill("Description (optional)", "Draw the main parts.").await;
    tab.shot("06-editing").await;
    tab.click("Done").await;
    tab.see("Draw the main parts.").await;
    tab.click("Accept & Create").await;
    tab.see("Interview created!").await;
    tab.see("Avg Duration").await;
    tab.shot("07-interview").await;

    // Add a candidate, who gets a personal link by email.
    tab.click("Add").await;
    tab.click("Create individually").await;
    tab.fill("Name", "Cam Reyes").await;
    tab.fill("Email", "cam@example.com").await;
    tab.shot("08-add-session").await;
    tab.click("Save and add").await;
    tab.see("Session added").await;
    tab.see("Not started").await;
    tab.shot("08-added").await;
    let link = app.mailed_link("cam@example.com", "/invite/").await;

    // The candidate takes the interview in a tab of their own.
    let candidate = Tab::open(&link).await;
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
    // Closing the app by accident keeps the interview and the drawing.
    candidate.no_problems();
    let folder = candidate.close().await;
    let candidate = Tab::start(folder, &link, &[]).await;
    candidate.click("Continue interview").await;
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
    tab.see("the people who took them").await;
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

    finish(vec![tab, candidate]).await;
}

/// Drags out a rectangle on the whiteboard.
/// Everything about creating an interview that needs no AI.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn an_interview_made_by_hand(pool: PgPool) {
    let app = start(pool).await;
    let ana = app.register("Ana").await;
    app.interview(&ana, json!([question("Why Rust?"), question("Why now?")]), json!({})).await;
    let tab = Tab::open(&app.url).await;
    sign_in(&tab, &ana.email).await;

    // The basics. Channels depend on each other, and anti-cheating says what it means.
    tab.click("New Interview").await;
    tab.click("Manual").await;
    tab.until("a title first", "__find('button', 'Create Interview')?.disabled").await;
    tab.fill("Title", "Platform Engineer").await;
    // The app draws the list of choices itself, with a mark at the current one.
    tab.point("field", "Tone").await;
    tab.until("the open list", "document.querySelector('select:open') !== null").await;
    tab.shot("30-choices").await;
    tab.enter().await;
    tab.until("the closed list", "document.querySelector('select:open') === null").await;
    tab.click("Voice").await;
    let switches = "[...document.querySelectorAll('[role=switch]')].filter((e) => e.getClientRects().length)
        .map((e) => e.ariaChecked).join()";
    tab.until("only chat", &format!("{switches} === 'true,false,false,false'")).await;
    tab.click("Voice").await;
    tab.click("Enable Anti-Cheating").await;
    tab.see("When enabled, interviewees will experience:").await;
    tab.click("Enable Anti-Cheating").await;
    tab.shot("30-manual").await;
    tab.click("Create Interview").await;
    tab.see("No questions yet").await;

    // Questions and criteria save themselves.
    tab.click("Add New").await;
    tab.click("Done").await;
    tab.see("This is required.").await;
    tab.fill("Question text", "How do you roll back?").await;
    tab.choose("Type", "Single Choice").await;
    tab.fill("Option A", "Redeploy the last version").await;
    tab.fill("Option B", "Wait").await;
    tab.click("Option A is correct").await;
    tab.shot("31-question").await;
    tab.click("Done").await;
    tab.click("Import Existing").await;
    tab.click("Why Rust?").await;
    tab.click("Why now?").await;
    tab.shot("32-import").await;
    tab.click("Import (2)").await;
    tab.see("2 questions imported").await;
    tab.click("Edit question 3").await;
    tab.click("Move up").await;
    tab.click("Delete question 1").await;
    tab.see("Delete question?").await;
    tab.click("Delete").await;
    tab.see("Questions (2)").await;
    tab.click("Add Criterion").await;
    tab.fill("Name of the criterion", "Judgement").await;
    tab.click("Done").await;
    tab.see("Assessment Criteria (1)").await;
    tab.shot("33-content").await;
    let path = format!("/orgs/{}/interviews?search=Platform", ana.org);
    let id = app.get(&path, &ana.token).await["items"][0]["id"].as_str().unwrap().to_owned();
    let start = Instant::now();
    let stored = loop {
        let stored = app.get(&format!("/interviews/{id}"), &ana.token).await;
        if stored["criteria"].as_array().unwrap().len() == 1 {
            break stored;
        }
        assert!(start.elapsed() < PATIENCE, "{stored}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    let texts: Vec<_> = stored["questions"].as_array().unwrap().iter().map(|q| q["text"].clone()).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert_ne!(texts[0], texts[1]);
    assert!(texts.iter().all(|text| text != "How do you roll back?"), "{texts:?}");

    // Settings wait for their button, and the link works at once.
    tab.click("Settings").await;
    tab.fill("AI Name", "Eva").await;
    tab.see("You have unsaved changes.").await;
    tab.click("Save Settings").await;
    tab.see("Settings saved").await;
    tab.click("Share").await;
    tab.see("This interview is invite-only").await;
    tab.shot("34-share").await;
    tab.click("Create shareable link").await;
    tab.see("Anyone with this link can start the interview.").await;
    let stored = app.get(&format!("/interviews/{id}"), &ana.token).await;
    assert_eq!(stored["settings"]["ai_name"], "Eva");
    assert_eq!((&stored["status"], &stored["settings"]["invite_only"]), (&json!("published"), &json!(false)));
    tab.click("Close").await;

    // The list as a table, where several can be deleted at once.
    tab.click("Interviews").await;
    tab.see("Manage and review all interview templates").await;
    tab.click("Table").await;
    tab.click("Created").await;
    tab.click("Select Platform Engineer").await;
    tab.shot("35-table").await;
    tab.click("Delete").await;
    tab.see("Delete 1 interview?").await;
    tab.click("Delete").await;
    tab.see("1 interview deleted").await;
    tab.gone("Platform Engineer").await;
    tab.see("Backend").await;
    finish(vec![tab]).await;
}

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

/// Nothing of the interview or question before may stay on the screen.
#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn a_new_link_or_question_replaces_the_old_one(pool: PgPool) {
    let app = start(pool).await;
    let ana = app.register("Ana").await;
    let choice = |text: &str| {
        json!({ "kind": "single_choice", "difficulty": "easy", "text": text,
                "options": [{ "label": "Kafka", "is_correct": true }, { "label": "Postgres" }] })
    };
    let one = app.interview(&ana, json!([question("Why Rust?")]), json!({})).await;
    let two = json!([choice("Pick the queue"), choice("Pick the log")]);
    let two = app.interview(&ana, two, json!({})).await;
    let link = |interview: &Value| format!("{}/i/{}", app.url, interview["public_slug"].as_str().unwrap());

    let candidate = Tab::open(&link(&one)).await;
    candidate.see("1 question").await;
    candidate.goto(&link(&two)).await;
    candidate.see("2 questions").await;
    // The same for the links in emails, where the older one may have expired.
    candidate.goto(&format!("{}/verify-email?token=old", app.url)).await;
    candidate.gone("Checking the link").await;
    candidate.goto(&app.mailed_link(&ana.email, "/verify-email").await).await;
    candidate.see("Your email address is confirmed.").await;
    candidate.goto(&link(&two)).await;
    candidate.see("2 questions").await;

    candidate.fill("Your name", "Cam").await;
    candidate.click("Start interview").await;
    candidate.see("Pick the queue").await;
    candidate.click("Postgres").await;
    candidate.see("Saved").await;
    candidate.click("Submit answer").await;
    candidate.see("Pick the log").await;
    let chosen = "document.querySelectorAll('[role=radio][aria-checked=true]').length";
    candidate
        .until("no choice yet", &format!("document.querySelector('[role=radio]') && {chosen} === 0"))
        .await;
    finish(vec![candidate]).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn a_recorded_video_interview_with_an_observer(pool: PgPool) {
    let app = start(pool).await;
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
    let candidate = Tab::open(&link).await;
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
    let tab = Tab::open(&app.url).await;
    sign_in(&tab, &ana.email).await;
    tab.click("Sessions").await;
    tab.see("the people who took them").await;
    tab.click("Cam").await;
    tab.click("Watch live").await;
    candidate.see("The team is watching").await;
    tab.until(
        "the candidate's camera",
        "[...document.querySelectorAll('video')].some((v) => v.videoWidth > 0 && !v.paused)",
    )
    .await;
    // A shared screen is a second picture.
    candidate.click("Share screen").await;
    tab.until(
        "the candidate's screen",
        "[...document.querySelectorAll('video')].filter((v) => v.videoWidth > 0 && v.clientWidth > 0).length === 2",
    )
    .await;
    tab.shot("23-observer").await;
    // A busy computer needs a while for the first picture of a recording.
    tokio::time::sleep(Duration::from_secs(2)).await;
    candidate.click("Stop sharing").await;
    tab.until("only the camera", "document.querySelectorAll('video.hidden').length === 1").await;

    candidate.click("Skip question").await;
    candidate.see("Pick the queues").await;
    candidate.click("Kafka").await;
    candidate.see("Saved").await;
    candidate.shot("24-video-choice").await;
    candidate.click("End").await;
    candidate.click("End interview").await;
    candidate.see("Your interview is complete.").await;
    candidate.see("You can close Evalora.").await;

    // The recording's last piece was stored after the interview ended.
    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    let detail =
        app.get(&format!("/sessions/{}", sessions["items"][0]["id"].as_str().unwrap()), &ana.token).await;
    let recordings = detail["recordings"].as_array().unwrap();
    for kind in ["video", "screen"] {
        assert!(recordings.iter().any(|recording| recording["kind"] == kind), "{kind}: {detail}");
    }
    assert_eq!(detail["answers"].as_array().unwrap().len(), 2);
    tab.goto(&format!("{}/sessions/{}", app.url, sessions["items"][0]["id"].as_str().unwrap())).await;
    tab.click("Part 1").await;
    tab.until("playback", "[...document.querySelectorAll('video')].some((v) => v.currentTime > 0)").await;
    tab.shot("25-recording").await;
    finish(vec![tab, candidate]).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn an_interview_with_anti_cheating(pool: PgPool) {
    let app = start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let mut optional = question("What would you change?");
    optional["is_required"] = json!(false);
    let questions = json!([question("Describe a consumer you built."), optional]);
    let settings = json!({ "anti_cheating_enabled": true, "recording_enabled": true });
    let interview = app.interview(&ana, questions, settings).await;

    // The start page names every rule first, for typed answers too.
    let candidate = Tab::open(&format!("{}/i/{}", app.url, interview["public_slug"].as_str().unwrap())).await;
    // Windows of other tests take the focus, which would count as leaving.
    candidate.page.execute(SetFocusEmulationEnabledParams::new(true)).await.unwrap();
    candidate.fill("Your name", "Cam").await;
    candidate.see("Your camera, microphone and screen are recorded.").await;
    candidate.see("Pasting from outside is blocked.").await;
    candidate.click("I understand and agree to this monitoring.").await;
    candidate.shot("27-strict-consent").await;
    candidate.click("Start interview").await;

    // Nobody gets in without a screen, and part of one is not enough.
    candidate.see("Camera: ready").await;
    candidate.see("Entire screen: not shared yet").await;
    assert_eq!(candidate.js("__find('button', 'Join interview').disabled").await, json!(true));
    candidate
        .js("const real = MediaStreamTrack.prototype.getSettings;
            MediaStreamTrack.prototype.getSettings = function () {
                MediaStreamTrack.prototype.getSettings = real; return { displaySurface: 'window' }; }; null")
        .await;
    candidate.click("Share screen").await;
    candidate.see("That was only a window.").await;
    candidate.shot("28-strict-lobby").await;
    candidate.click("Share screen").await;
    candidate.see("Entire screen: ready").await;
    candidate.click("Join interview").await;
    candidate.see("Describe a consumer you built.").await;
    candidate.see("Your screen is shared").await;
    candidate.see("Recording").await;

    // Text from outside stays out. Text from the interview itself may be pasted.
    let paste = |text: &str| {
        format!(
            "(() => {{ const clipboardData = new DataTransfer(); clipboardData.items.add({}, 'text/plain');
               return __find('field', 'Your message').dispatchEvent(new ClipboardEvent('paste', {{ clipboardData, bubbles: true, cancelable: true }})); }})()",
            json!(text)
        )
    };
    assert_eq!(candidate.js(&paste("An answer from elsewhere")).await, json!(false));
    candidate.see("Pasting from outside the interview is blocked.").await;
    let covered = "(() => { const [a, b] = [document.querySelector('[role=status][aria-live=polite]'), __find('button', 'Send')]
            .map((e) => e.getBoundingClientRect()); return a.bottom > b.top && a.right > b.left; })()";
    assert_eq!(candidate.js(covered).await, json!(false), "the notice covers the button");
    candidate.fill("Your message", "My own words").await;
    candidate
        .js("document.activeElement.select(); document.activeElement.dispatchEvent(new ClipboardEvent('copy', { bubbles: true })); null")
        .await;
    assert_eq!(candidate.js(&paste("My own words\r\n")).await, json!(true));

    // Leaving is noted and said. Without the screen, the interview waits.
    candidate
        .js("Object.defineProperty(document, 'hidden', { value: true, configurable: true });
            document.dispatchEvent(new Event('visibilitychange')); delete document.hidden; null")
        .await;
    candidate.see("You have left the interview 1 time.").await;
    candidate.shot("29-strict-left").await;
    candidate.click("I understand, continue").await;
    candidate.gone("You left the interview").await;
    candidate.js("evalora.stop('screen'); null").await;
    candidate.see("Share your screen to continue").await;
    candidate.click("Share screen").await;
    candidate.gone("Share your screen to continue").await;
    candidate.click("Send").await;
    candidate.see("Optional").await;
    candidate.shot("29-strict-chat").await;
    candidate.click("End").await;
    candidate.click("End interview").await;
    candidate.see("You can close Evalora.").await;

    // The team sees both recordings and what was noted.
    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    let path = format!("/sessions/{}", sessions["items"][0]["id"].as_str().unwrap());
    let detail = app.get(&path, &ana.token).await;
    let kinds = |list: &str| -> Vec<String> {
        detail[list].as_array().unwrap().iter().map(|item| item["kind"].as_str().unwrap().into()).collect()
    };
    let (recordings, events) = (kinds("recordings"), kinds("events"));
    assert!(["video", "screen"].iter().all(|kind| recordings.iter().any(|own| own == kind)), "{detail}");
    for event in ["paste_blocked", "page_hidden", "screen_share_off"] {
        assert_eq!(events.iter().filter(|kind| *kind == event).count(), 1, "{event}: {events:?}");
    }
    finish(vec![candidate]).await;
}

/// What the fake microphone hears, over and over: two seconds of something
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
    let file = std::env::temp_dir().join("evalora-answer.wav");
    std::fs::write(&file, evalora_voice_engine::to_wav(&samples, rate)).unwrap();
    file
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn a_spoken_answer_moves_the_interview_on(pool: PgPool) {
    let microphone = format!("--use-file-for-fake-audio-capture={}", spoken_answer().display());
    let app = start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let questions = json!([question("Describe a consumer you built."), question("What would you change?")]);
    let interview = app.interview(&ana, questions, json!({})).await;

    let link = format!("{}/i/{}", app.url, interview["public_slug"].as_str().unwrap());
    let candidate = Tab::open_with(&link, &[&microphone]).await;
    candidate.fill("Your name", "Cam").await;
    candidate.click("Voice").await;
    candidate.click("Start interview").await;
    candidate.see("Microphone: ready").await;
    // The voice connection fails until the app gives up, and then the candidate starts it again.
    candidate
        .js("const [Real, later] = [WebSocket, setTimeout]; window.cut = true;
            window.WebSocket = new Proxy(Real, { construct(target, args) {
                if (!cut) return new target(...args);
                const closed = { readyState: 3, send() {}, close() {} };
                later(() => closed.onclose());
                return closed;
            } });
            window.setTimeout = (run, wait, ...rest) => later(run, cut ? 0 : wait, ...rest); null")
        .await;
    candidate.click("Join interview").await;
    candidate.see("Reconnect voice").await;
    candidate.js("window.cut = false; null").await;
    candidate.click("Reconnect voice").await;
    candidate.gone("Reconnect voice").await;
    candidate.see("Describe a consumer you built.").await;
    // Nothing is typed or clicked from here on.
    candidate.see("I committed offsets manually.").await;
    candidate.see("What would you change?").await;
    candidate.shot("26-voice").await;

    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    let path = format!("/sessions/{}", sessions["items"][0]["id"].as_str().unwrap());
    let messages = app.get(&path, &ana.token).await["messages"].clone();
    assert!(messages.as_array().unwrap().iter().any(|m| m["source"] == "voice"), "{messages}");
    finish(vec![candidate]).await;

    // A practice answer can be spoken too.
    let practice = json!({ "interview_id": interview["id"], "channel": "voice" });
    app.post("/practice-sessions", &ana.token, practice).await;
    let tab = Tab::open_with(&app.url, &[&microphone]).await;
    sign_in(&tab, &ana.email).await;
    tab.click("Practices").await;
    tab.click("Backend").await;
    tab.click("Record").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    tab.click("Stop recording").await;
    let answer = "__find('field', 'Your answer')?.value === 'I committed offsets manually.'";
    tab.until("the spoken answer", answer).await;
    finish(vec![tab]).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn every_screen_works_in_the_dark_theme(pool: PgPool) {
    every_screen(pool, "dark", 1440, 900).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn every_screen_works_in_the_light_theme(pool: PgPool) {
    every_screen(pool, "light", 1440, 900).await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
#[ignore = "needs the Windows app"]
async fn every_screen_fits_on_a_phone(pool: PgPool) {
    every_screen(pool, "dark", 390, 844).await;
}

async fn every_screen(pool: PgPool, theme: &str, width: i64, height: i64) {
    let app = start(pool).await;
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
        ("new-interview", "/interviews/new".into(), "Generate Interview"),
        ("interview", format!("/interviews/{id}"), "Import Existing"),
        ("interview-settings", format!("/interviews/{id}?tab=settings"), "Save Settings"),
        ("interview-sessions", format!("/interviews/{id}?tab=sessions"), "Cam Reyes"),
        ("interview-practices", format!("/interviews/{id}?tab=practices"), "In progress"),
        ("sessions", "/sessions".into(), "Cam Reyes"),
        ("candidates", "/sessions?tab=candidates".into(), "Add candidate"),
        ("session", path("/sessions", &session["id"]), "Your team's decision"),
        ("candidate", path("/candidates", &person["id"]), "Upload resume"),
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
    // The app reads the theme when someone signs in.
    let profile = json!({ "name": "Ana", "headline": "", "theme": theme });
    app.put("/me", &ana.token, profile).await;
    let tab = Tab::open(&app.url).await;
    sign_in(&tab, &ana.email).await;
    tab.until("the theme", &format!("document.documentElement.dataset.theme === '{theme}'")).await;
    tab.size(width, height).await;
    for (name, path, text) in &screens {
        tab.goto(&format!("{}{path}", app.url)).await;
        tab.see(text).await;
        tab.shot(&format!("{theme}-{width}-{name}")).await;
        tab.fits(name).await;
    }
    finish(vec![tab]).await;
}
