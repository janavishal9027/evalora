# Deployment

Evalora is one server program, a PostgreSQL database and a folder or S3 bucket for files. People use it through the [Windows](#windows), [Android](#android) and [iOS](#ios) apps. `.env.example` lists every setting.

## Docker Compose

```sh
cp .env.example .env
```

Fill in `JWT_SECRET`, `ENCRYPTION_KEY` and `POSTGRES_PASSWORD`, set `PUBLIC_URL` to the address the apps will connect to, and start it:

```sh
docker compose up --build --detach
```

The server listens on port 8080 of the same machine only. `DATABASE_URL`, `BIND_ADDR` and `STORAGE_DIR` are set by Compose, so their values in `.env` are ignored.

### HTTPS

Put a reverse proxy with a certificate in front of port 8080, set `PUBLIC_URL` to the `https://` address, and set `TRUST_PROXY=true`. The phone apps can't run voice or video interviews without HTTPS, and passwords should never travel without it.

The proxy must:

- pass WebSocket upgrades for `/api/v1/live/*` and `/api/v1/sessions/*/observe`;
- not buffer responses, or the interviewer's words arrive all at once;
- allow request bodies of 64 MB, for recordings;
- set `X-Forwarded-For` itself. With `TRUST_PROXY=true` the server believes its last entry, so never set it when people can reach the server directly.

With [Caddy](https://caddyserver.com), this is enough:

```
evalora.example.com {
	reverse_proxy 127.0.0.1:8080
}
```

### Running candidates' code

Evalora never runs code itself. It sends it to [Piston](https://github.com/engineer-man/piston), which gives each program its own namespace, no network, and limits on time, memory and output. Without it, candidates can write code but not run it.

Add to `.env`, then run `docker compose up --detach` again:

```
COMPOSE_PROFILES=sandbox
PISTON_URL=http://sandbox:2000
```

The first start downloads the languages, which takes a few minutes. `docker compose logs sandbox-languages` shows the progress.

Piston needs a privileged container. That is a real risk if someone finds a way out of its sandbox. On a public server, run Piston on a separate machine that holds nothing else, and let only Evalora reach it. Piston has no authentication of its own.

## Without Docker

```sh
cargo build --release --package evalora-server
```

Copy `target/release/evalora-server`, set the variables from `.env.example`, and start it.

## Giving people the apps

Emails link to your server. The page there opens the app, and offers the downloads you name in `WINDOWS_APP_URL`, `ANDROID_APP_URL` and `IOS_APP_URL`. Set them before inviting anyone: without them, the page can only tell candidates that they need the app.

Build the apps with `EVALORA_SERVER_URL=https://evalora.example.com` to fill in your server's address on the sign-in page. A link sets it too, so candidates never type it.

## Windows

```sh
dx bundle --desktop --release --package evalora-desktop --package-types nsis --out-dir dist
```

This makes an installer for the current user. It also registers `evalora://` links, which the uninstaller removes. It is not signed, so Windows SmartScreen warns about it until you sign it with your own certificate. The app needs WebView2. Windows 11 includes it, and the installer downloads it where it is missing.

## Android

```sh
rustup target add aarch64-linux-android
dx build --android --release --package evalora-mobile --target aarch64-linux-android
```

- Android 10 or newer is required. Building needs the Android 16 SDK platform (`platforms;android-36`).
- The server address must be `https://`. Android's web view refuses the unencrypted WebSocket that voice and video use.
- Google Play needs a signed bundle. Add an `[android.signing]` section to `apps/mobile/Dioxus.toml` on the build machine and don't commit it, because it holds passwords.
- `dx` 0.7.12 always writes its own launcher icon. Replace the `mipmap` files in the generated project before publishing. It also targets Android 14, and Google Play may ask for a newer version: set `target_sdk` in `apps/mobile/Dioxus.toml`, then check that the status bar doesn't cover the app.

## iOS

This needs a Mac with Xcode. For the simulator:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
dx build --ios --package evalora-mobile --target aarch64-apple-ios-sim
```

For an iPhone or iPad:

```sh
dx build --ios --release --device --package evalora-mobile --target aarch64-apple-ios
```

- iOS installs only signed apps. That takes an [Apple Developer account](https://developer.apple.com/programs/), a certificate and a provisioning profile for `io.github.janavishal9027.evalora`, or for your own identifier in `apps/mobile/Dioxus.toml`.
- Testers get the app through TestFlight, everyone else through the App Store. Apple reviews the app first, except for testers in your own team.
- The server address must be `https://`, as on Android.
- `dx` 0.7.12 adds no app icon, which the App Store requires. Add one to the app before signing it.

## Operating it

| Topic | What to know |
|---|---|
| Health | `/healthz` answers while the process runs. `/readyz` also checks the database |
| Logs | One line per request with its ID, which is also in the `x-request-id` response header. `LOG_FORMAT=json` suits log collectors. Query strings and request bodies are never logged |
| Backups | Back up the database, the files, and `ENCRYPTION_KEY` separately. Without the key, stored provider keys and invitation links can't be read |
| Changing `JWT_SECRET` | Everyone signs in again |
| Changing `ENCRYPTION_KEY` | Every AI provider key must be entered again, and open candidate invitations must be withdrawn and sent again |
| Updates | Start the new version. It applies new migrations before accepting requests |
| Email | Failed messages are retried with growing pauses. Rows in `email_outbox` with no `sent_at` are still waiting or have run out of attempts |
| Support messages | Stored in `support_tickets`, and also sent to `SUPPORT_EMAIL` if it is set |
| Deleting data | Deleting a session, candidate or interview also deletes its recordings and resume files |

## Live observation

A team member watches a video interview over a direct WebRTC connection. Behind strict firewalls that needs a TURN server, set with `ICE_SERVERS`. Recording is separate and works without it.

## Rate limits

They protect against password guessing and floods. They are the same for everyone and don't depend on any plan.

| Requests | Allowed at once | Then |
|---|---|---|
| Sign-in, registration, password recovery, starting a public interview | 10 | 10 per minute |
| Requests that call an AI provider or run code | 60 | 1 per second |
| Everything else | 600 | 20 per second |

## More than one server

One server is the supported setup. The background worker already claims jobs in the database, so several can share it. Three things live in memory and would need a shared store such as Redis first:

- rate limits, which would otherwise count separately on each server;
- the lock that keeps two replies to one interview from running at the same time;
- the rooms that connect a candidate to an observer.

Until then, a load balancer that always sends a client to the same server covers the first two. Observers would also have to reach the candidate's server.
