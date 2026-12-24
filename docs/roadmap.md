# Roadmap

What is built, how it was checked, and what is still open. **Checked** means a test or a real run covers it. Parts that were written but never run in their real environment are listed as such.

## Phases

| Phase | State | How it was checked |
|---|---|---|
| 1. Research and architecture | Done | [Requirements](requirements.md), [architecture](architecture/README.md), [database](database/README.md) |
| 2. Rust workspace | Done | Builds, formatting and lints pass |
| 3. Design system | Done | 23 screens in dark, light and phone sizes, in the Windows app |
| 4. Accounts, organizations, projects, roles | Done | API, security and interface tests |
| 5. Interviews, builder, templates, AI generation | Done | API and interface tests, with a stand-in AI provider. A free model on OpenRouter has generated an interview |
| 6. Candidates, resumes, invitations | Done | API and interface tests |
| 7. Interview engine and chat | Done | Unit, API and interface tests |
| 8. Voice and video | Done, not yet used with real speech services | In the Windows app: a spoken answer, video, recording and live observation, with stand-in speech services |
| 9. Live coding, whiteboard, integrity monitoring, anti-cheating | Done, not yet used with a real sandbox | Interface tests, with a stand-in sandbox and a stand-in screen |
| 10. AI evaluation and reports | Done | Engine tests and an interface test, with a stand-in AI provider |
| 11. Practice, coaching, answer bank | Done | API and interface tests |
| 12. Windows, Android, iOS | Windows done. **Android and iOS not tried on a real device yet** | Windows: CI installs the app with its installer, runs the interface tests in it, and uninstalls it. Android and iOS: CI installs the app on an emulator and a simulator, and opens links in it |
| 13. Testing and optimization | Tests done. No load testing | See [Tests](development.md#tests) |
| 14. Deployment | Done, not yet used on a public server | CI builds the image, starts the Compose setup and checks that the server answers |

## Not checked yet

These need accounts, hardware or tools that were not available during development.

| What | Why it matters | How to check |
|---|---|---|
| OpenAI, Gemini, Hugging Face, Ollama and Claude | Requests follow each provider's documentation, but no real model has answered yet. OpenRouter has | Add a provider in the app and press **Test**, then generate an interview |
| Real speech to text and text to speech | Speed and quality depend on the service | Take a voice interview and interrupt the interviewer |
| Android on a device | An emulator shows that the app starts, follows links and reaches a server, but not how it feels to use | Install the app from the `android` job on a phone, then try voice, video, the Back button and saving a file |
| iOS on a device | The same, with a simulator. iPhones also need a signed app | Build it with an Apple Developer account, then try the same things |
| Piston | Requests follow its documentation | Turn on the sandbox and run code in each language |
| Google and GitHub sign-in | Tested with a stand-in. The real ones need registered applications | Set the client ID and secret, then sign in |
| SMTP and S3 | Needs real servers | Send an invitation, and record an interview |
| Sharing a real screen | The tests share a stand-in, so nobody has used Windows' own dialog for choosing a screen in the app yet | Take an interview with anti-cheating |
| WebRTC across networks | Tested on one machine only | Watch an interview from another network, with a TURN server |

## Not planned

Web, macOS and Linux apps. Evalora supports Windows, Android and iOS. The [architecture](architecture/README.md#decisions) says what that costs.

## Ideas for later

- Several servers sharing rate limits and live rooms. [Deployment](deployment/README.md#more-than-one-server) says what is needed.
- A signed Windows installer, icons for the phone apps, and entries in Google Play and the App Store.
- `https://` links that open the phone apps directly, without the page in between. Each server's address has to be built into the app for that.
- Translations. Interviews can run in many languages, but the interface is in English.
