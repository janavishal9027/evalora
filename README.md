# Evalora

**Intelligent Interviews. Smarter Evaluations.**

Evalora is an AI interview platform written in Rust. A hiring team describes an interview and shares a link. An AI interviewer runs the conversation by chat, voice or video, asks follow-up questions, and writes a report that quotes the candidate's own words. A person makes the decision. Anyone can also practise with the same interviews and get coaching.

You host it yourself and connect your own AI provider. There are no plans, credits or limits on use.

![Dashboard with totals and daily charts](docs/images/dashboard.png)

| Interview with a whiteboard question | Report |
|---|---|
| ![A system design question with a drawing and the conversation beside it](docs/images/interview.png) | ![A report with an overall score and a notice that an AI wrote it](docs/images/report.png) |

*The pictures come from the automated tests, which use a stand-in AI provider.*

## Features

- **Interviews** from a description, a template or a blank page. An AI drafts them while you watch, from your own words, a job description or a resume, and changes the draft when you ask. Eight question types, follow-up depth, scoring criteria and a question library.
- **Candidates** added one by one, from CSV or Excel files, or from PDF resumes, and invited with personal links that expire. Each interview shows who was invited, who finished and how they scored.
- **Live interviews** by chat, voice or video that survive a lost connection, with a code editor, a whiteboard and optional recording. Team members can watch a video interview live.
- **Reports** with scores for each question and criterion, checked quotes, strengths and gaps. They never replace a person's decision.
- **Practice** with coaching, sample answers, score history and a personal answer bank.
- **Teams** with projects, five roles, an audit log and a [REST API](docs/api/README.md).
- **AI providers**: OpenAI, Google Gemini, Anthropic Claude, OpenRouter, Hugging Face, Ollama, and anything compatible with OpenAI's API. If one fails, the next takes over.
- **Integrity signals** such as leaving the page or pasting. An optional anti-cheating mode also requires the camera, microphone and entire screen, and blocks pasting from outside. Candidates agree first, and everything noted is shown as a signal, not as proof of cheating.

Evalora runs as an app on **Windows, Android and iOS**, for hiring teams and candidates alike. There is no web version: a link from an email opens a small page that starts the app or says where to get it. The phone apps have not been tried on a real device yet. The [roadmap](docs/roadmap.md) lists what has been checked and what has not.

## Start the server with Docker

The apps need a server, which you host. You need Docker with Compose.

```sh
git clone https://github.com/janavishal9027/evalora.git
cd evalora
cp .env.example .env
```

Fill in `JWT_SECRET`, `ENCRYPTION_KEY` and `POSTGRES_PASSWORD` in `.env`. The comments there say how to generate them. Then:

```sh
docker compose up --build --detach
```

The server now listens on `http://localhost:8080`.

## Get the app

| Platform | How |
|---|---|
| Windows 10 and 11 | Build the installer as [Deployment](docs/deployment/README.md#windows) describes, or download `evalora-windows` from a run on the [Actions page](https://github.com/janavishal9027/evalora/actions) |
| Android 10 and newer | Build it, or download `evalora-android-debug` from the same place, for testing |
| iOS 16.4 and newer | Build it on a Mac. Apple allows it on an iPhone only when it is [signed with a developer account](docs/deployment/README.md#ios) |

The sign-in page asks for the address of your server. Create an account there, then add an AI provider under **Project Settings → AI providers**.

To run the server without Docker, or to change the code, see [Development](docs/development.md).

## Documentation

| Document | For |
|---|---|
| [Requirements](docs/requirements.md) | What Evalora does, for whom, and its known limits |
| [Architecture](docs/architecture/README.md) | How it is built, and why |
| [Database](docs/database/README.md) | Tables and conventions |
| [API](docs/api/README.md) | Using Evalora from your own programs |
| [AI providers](docs/ai-providers.md) | Choosing models, and practising for free |
| [Development](docs/development.md) | Running, testing and changing the code |
| [Deployment](docs/deployment/README.md) | Running it for others: HTTPS, code sandbox, backups, app installers |
| [Roadmap](docs/roadmap.md) | What is done, checked and still open |

## Licence

[MIT](LICENSE). Evalora is a Rust rewrite of the workflows in [Aural](https://github.com/1146345502/aural-oss), and adapts its visual style, templates and some prompt text under the same licence. [NOTICE](NOTICE) has the details, along with the licences for icons and fonts.
