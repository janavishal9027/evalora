# Development

## What you need

| Tool | Version | For |
|---|---|---|
| Rust | Installed by `rustup` from [`rust-toolchain.toml`](../rust-toolchain.toml) | Everything |
| PostgreSQL | 15 or newer | The server and its tests |
| [Dioxus CLI](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.12) (`dx`) | 0.7.12 | The apps |
| [Tailwind CSS standalone CLI](https://github.com/tailwindlabs/tailwindcss/releases/tag/v4.3.5) | 4.3.5 | Only when you change styles |

Each app also needs its own system: Windows with WebView2 for the Windows app, the Android SDK and NDK for Android, and a Mac with Xcode for iOS. The server and most tests run anywhere.

Node.js is not needed. `dx` 0.7.12 reports that it is incompatible with Dioxus 0.7.10. That is expected: 0.7.10 is the newest library release, and the two work together.

## Run it

Create a database, then copy `.env.example` to `.env` and fill in the three required values. The comments in the file say how to generate them.

```sh
createuser --pwprompt evalora
createdb --owner=evalora evalora
cp .env.example .env
```

Start the server. It applies database migrations first.

```sh
cargo run --package evalora-server
```

Then start an app in a second terminal, and create an account in it:

```sh
dx serve --desktop --package evalora-desktop    # Windows
dx serve --android --package evalora-mobile     # with ANDROID_HOME and ANDROID_NDK_HOME set
dx serve --ios --package evalora-mobile         # on a Mac
```

`dx serve` reloads the interface when you change it. The sign-in page asks for the server, and suggests `http://localhost:8080`. The Android emulator calls your computer `http://10.0.2.2:8080`. Voice and video on Android need an `https://` address.

Add an AI provider under **Project Settings → AI providers**. Without one, Evalora still runs interviews by asking the questions word for word, but it can't write follow-ups, reports or coaching. [AI providers](ai-providers.md) shows how to do this for free.

Without `SMTP_HOST`, emails are printed in the server log, so you can copy confirmation and invitation links from there. Paste them into **Open a link** in the app. `evalora://` links work once the app is installed from its installer.

### Two things to know about `dx`

- Run it from the repository root with `--package`. It stops with an error inside the folders of the apps.
- If you set `CARGO_TARGET_DIR`, make it an absolute path.

## Styles

`crates/ui/tailwind.css` holds the design tokens and `crates/ui/assets/app.css` is generated from it and the Rust sources. The generated file is committed, so building the app does not need Tailwind. After changing classes or tokens:

```sh
tailwindcss --input crates/ui/tailwind.css --output crates/ui/assets/app.css --minify
```

CI fails if the committed file is out of date.

## Tests

The API and database tests create and drop their own databases, so `DATABASE_URL` must point at a server where its user may do that.

```sh
export DATABASE_URL=postgres://evalora:evalora@localhost:5432/evalora
cargo test                          # server crates
cargo test --package evalora-ui     # interface logic
```

The interface tests start the real server and drive the real Windows app through WebView2's debugging port. A stand-in replaces the AI provider and code sandbox, so they need no keys. They run on Windows only, and windows open on the screen meanwhile. Use a normal terminal: WebView2 refuses this kind of control to programs that run as administrator. CI has no other choice there, so it sets `EVALORA_ADMINISTRATOR`, and the tests then write a [WebView2 policy](https://learn.microsoft.com/microsoft-edge/webview2/concepts/security) for the whole computer. Don't set it on your own.

```sh
dx build --desktop --package evalora-desktop
EVALORA_APP=target/dx/evalora/debug/windows/app/evalora.exe \
  cargo test --package evalora-api --test windows_app -- --ignored --test-threads=2
```

Set `EVALORA_SHOTS` to an absolute folder path to keep a screenshot of every screen. A failed test adds `failure-<test name>.png`. In CI, they are in the `screenshots` file of the `windows` job.

`tests/phone/links.sh android` and `tests/phone/links.sh ios` check an app installed on a running emulator or simulator. They open two links and check that the app starts, asks the server in the link, and draws its answer. On Android, they also check that:

- Back returns to the first link;
- the app stays open while the system's theme changes;
- a second window can replace the first one;
- the app comes back when its process ends;
- the app starts four more times without its data, like after installing it;
- it remembers what it saved just before it was closed;
- Android recorded no crash.

The emulator runs without Google Play services, because they restart several times on a new phone, which can end the app at any moment of the test.

In CI, the Android builds take their libraries from [Google's copy of Maven Central](../.github/maven-central-copy.gradle) and keep them between runs, because Maven Central often refuses GitHub's shared addresses with "429 Too Many Requests". Builds on your own computer use Maven Central as usual.

| Suite | Covers |
|---|---|
| `crates/*/src` unit tests | Validation, roles, scoring, session flow, prompts, providers, voice detection, encryption |
| `crates/database/tests` | Every repository, constraints, and that database values match the Rust enums |
| `crates/api/tests/journey.rs` | Registration to report, invitations, voice over WebSocket, practice |
| `crates/api/tests/security.rs` | Access between organizations, token replay, browser sign-in, link pages, API key limits, consent, private addresses |
| `crates/api/tests/windows_app.rs` | The same journeys in the Windows app, starting it again and with a link, a second link while the first is open, Google and GitHub sign-in with a stand-in, an answer spoken into the microphone after the voice connection was lost and started again, a recorded video interview with an observer, an interview made by hand, one with anti-cheating, and 23 screens in dark, light and phone sizes |
| `apps/desktop/src/instance.rs` | A second start hands its link to the open window |
| `tests/phone/links.sh` | Android and iOS: installing, starting, links, network and drawing. Android: the Back button, a change of theme, a second window, the end of its process, and what the app remembers |

## Conventions

- `cargo fmt` and `cargo clippy -- -D warnings` must pass. Clippy flags `unwrap()` and `expect()` outside tests.
- All SQL lives in `crates/database`, and queries for organization data filter by organization.
- Types shared by server and interface live in `crates/domain::api`. Changing one changes both sides and the OpenAPI document.
- Wrap a component in `Fresh` when it must start again for another person, question or link. Dioxus compares a `key` only between the items of a list, so on a single component it has no effect.
- A new endpoint is declared once, in its route file's `endpoints()` list. That adds the route and its documentation together.
- Record a change to structure or a trade-off in [Architecture](architecture/README.md).
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org): `type(scope): summary`.
