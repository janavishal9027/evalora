# Roadmap

What is built, how it was checked, and what is still open. **Checked** means a test or a real run covers it. Parts that were written but never run in their real environment are listed as such.

## Phases

| Phase | State | How it was checked |
|---|---|---|
| 1. Research and architecture | Done | [Requirements](requirements.md), [architecture](architecture/README.md), [database](database/README.md) |
| 2. Rust workspace | Done | Builds, formatting and lints pass |
| 3. Design system | Done | 21 screens in dark, light and phone sizes, in a browser |
| 4. Accounts, organizations, projects, roles | Done | API, security and browser tests |
| 5. Interviews, builder, templates, AI generation | Done | API and browser tests, with a stand-in AI provider |
| 6. Candidates, resumes, invitations | Done | API and browser tests |
| 7. Interview engine and chat | Done | Unit, API and browser tests |
| 8. Voice and video | Done, not yet used with real speech services | In a browser: a spoken answer, video, recording and live observation, with stand-in speech services |
| 9. Live coding, whiteboard, integrity monitoring | Done, not yet used with a real sandbox | Browser tests, with a stand-in sandbox |
| 10. AI evaluation and reports | Done | Engine tests and browser test, with a stand-in AI provider |
| 11. Practice, coaching, answer bank | Done | API and browser tests |
| 12. Web, Windows, Android | Web and Windows done. **Android not tried on a device yet** | Web: debug and optimized builds. Windows: installer built but not installed. Sign-up, restart, camera and microphone were tried in the app itself. Android: CI builds the app |
| 13. Testing and optimization | Tests done. No load testing | See [Tests](development.md#tests) |
| 14. Deployment | Done, not yet used on a public server | CI builds the image, starts the Compose setup and checks that the server and the web page answer |

## Not checked yet

These need accounts, hardware or tools that were not available during development.

| What | Why it matters | How to check |
|---|---|---|
| OpenAI, Gemini, OpenRouter, Ollama and Claude | Requests follow each provider's documentation, but no real model has answered yet | Add a provider in the app and press **Test**, then generate an interview |
| Real speech to text and text to speech | Speed and quality depend on the service | Take a voice interview and interrupt the interviewer |
| Android on a device | CI builds the app, but nobody has opened it | Install the app from the `android` job on a phone, then try voice and video |
| Piston | Requests follow its documentation | Turn on the sandbox and run code in each language |
| Google and GitHub sign-in | Needs registered applications | Set the client ID and secret, then sign in |
| SMTP and S3 | Needs real servers | Send an invitation, and record an interview |
| WebRTC across networks | Tested on one machine only | Watch an interview from another network, with a TURN server |

## Ideas for later

- macOS, Linux and iOS builds. The shared application should need only packaging.
- Google and GitHub sign-in in the installed apps.
- Several servers sharing rate limits and live rooms. [Deployment](deployment/README.md#more-than-one-server) says what is needed.
- A signed Windows installer, and an Android launcher icon.
- Translations. Interviews can run in many languages, but the interface is in English.
