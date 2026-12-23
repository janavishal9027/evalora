# Development

## What you need

| Tool | Version | For |
|---|---|---|
| Rust | Installed by `rustup` from [`rust-toolchain.toml`](../rust-toolchain.toml) | Everything |
| PostgreSQL | 15 or newer | The server and its tests |
| [Dioxus CLI](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.12) (`dx`) | 0.7.12 | Web, desktop and Android apps |
| [Tailwind CSS standalone CLI](https://github.com/tailwindlabs/tailwindcss/releases/tag/v4.3.5) | 4.3.5 | Only when you change styles |
| Chrome or Edge | Current | Browser tests |

Node.js is not needed. `dx` 0.7.12 reports that it is incompatible with Dioxus 0.7.10. That is expected: 0.7.10 is the newest library release, and the two work together.

## Run it

Create a database, then copy `.env.example` to `.env` and fill in the three required values. The comments in the file say how to generate them.

```sh
createuser --pwprompt evalora
createdb --owner=evalora evalora
cp .env.example .env
```

Build the web app, then start the server with it. The server applies database migrations when it starts.

```sh
dx build --web --package evalora-web
STATIC_DIR=target/dx/evalora-web/debug/web/public cargo run --package evalora-server
```

In PowerShell, set the variable first: `$env:STATIC_DIR = "target/dx/evalora-web/debug/web/public"`.

Open <http://localhost:8080> and create an account. Then add an AI provider under **Project Settings → AI providers**. Without one, Evalora still runs interviews by asking the questions word for word, but it can't write follow-ups, reports or coaching.

Without `SMTP_HOST`, emails are printed in the server log, so you can copy confirmation and invitation links from there.

### Change the interface with live reload

Leave the server running. In a second terminal:

```sh
dx serve --web --package evalora-web --port 3000
```

The app opens on port 3000 and passes API calls to port 8080. Set `ALLOWED_ORIGINS=http://localhost:3000` in `.env`, or signing in will not survive a page reload.

Voice and video interviews don't connect on port 3000, because the proxy in `dx` 0.7.12 drops the WebSocket subprotocol that carries the token. Try those on port 8080 with a built web app.

### Desktop and Android

```sh
dx serve --desktop --package evalora-desktop
dx serve --android --package evalora-mobile
```

Both ask for the server address on the sign-in page. Set `EVALORA_SERVER_URL` while building to change the suggested one. Android needs the Android SDK and NDK, with `ANDROID_HOME` and `ANDROID_NDK_HOME` set. See [Deployment](deployment/README.md#windows) for installers.

### Two things to know about `dx`

- Run it from the repository root with `--package`. It stops with an error inside `apps/web`.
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

The browser tests start the real API, serve the built web app, and click through it in headless Chrome. A stand-in replaces the AI provider and code sandbox, so they need no keys.

```sh
dx build --web --package evalora-web
EVALORA_WEB_DIR=target/dx/evalora-web/debug/web/public \
  cargo test --package evalora-api --test browser -- --ignored --test-threads=2
```

Set `EVALORA_SHOTS` to an absolute folder path to keep a screenshot of every screen. A failed test adds `failure-<test name>.png`. In CI, they are in the `screenshots` file of the `test` job.

| Suite | Covers |
|---|---|
| `crates/*/src` unit tests | Validation, roles, scoring, session flow, prompts, providers, voice detection, encryption |
| `crates/database/tests` | Every repository, constraints, and that database values match the Rust enums |
| `crates/api/tests/journey.rs` | Registration to report, invitations, voice over WebSocket, practice |
| `crates/api/tests/security.rs` | Access between organizations, token replay, API key limits, consent, private addresses |
| `crates/api/tests/browser.rs` | The same journeys in a browser, an answer spoken into the microphone, a recorded video interview with an observer, a slow stylesheet, and 21 screens in dark, light and phone sizes |

## Conventions

- `cargo fmt` and `cargo clippy -- -D warnings` must pass. Clippy flags `unwrap()` and `expect()` outside tests.
- All SQL lives in `crates/database`, and queries for organization data filter by organization.
- Types shared by server and interface live in `crates/domain::api`. Changing one changes both sides and the OpenAPI document.
- A new endpoint is declared once, in its route file's `endpoints()` list. That adds the route and its documentation together.
- Record a change to structure or a trade-off in [Architecture](architecture/README.md).
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org): `type(scope): summary`.
