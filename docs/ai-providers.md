# AI providers

Evalora uses AI for four things, and you choose a model for each under **Project Settings → AI providers**:

| Field | Used for | Without it |
|---|---|---|
| Chat model | Follow-up questions, generated interviews, reports and practice coaching | Interviews follow your script word for word, and there are no reports or coaching |
| Speech to text | Spoken answers | Candidates type |
| Text to speech, Voice | The interviewer's voice | The device's own voice reads the questions |

If **Test** answers "The provider rejected the API key", the provider doesn't know the key: it was deleted, disabled or has expired, or it is of the wrong kind. OpenRouter's [management keys](https://openrouter.ai/docs/guides/overview/auth/management-api-keys), for example, look like normal keys but can't be used for chat. Create a new key on the provider's website, press the pencil next to the provider in Evalora and save the new key there.

If it answers "Provider returned error" and names a company, that company runs the model behind OpenRouter and refused the request or is busy. Your key is fine. Free models do this now and then: use `openrouter/free`, see [below](#practising-for-free). If the message is about a daily limit, today's free requests are used up; OpenRouter counts them per day in UTC.

Models are named by their **ID**, such as `google/gemma-4-26b-a4b-it`, not by the title on the provider's website. Press **Test** after saving: it sends each model a tiny request.

If there are several providers, the lowest **Order** is used first and the next one takes over when it fails. This works separately for chat, speech to text and text to speech, so one provider can do the chat and another the listening.

## Practising for free

Checked in December 2026. Providers change their free offers often.

| What | Set up | Cost and limits |
|---|---|---|
| Chat | Provider **OpenRouter**, chat model `openrouter/free` | Free. [20 requests a minute and 50 a day](https://openrouter.ai/docs/api/reference/limits), or 1,000 a day once you have bought 10 credits |
| Speech to text | A Whisper model from Hugging Face, see below | Free, without limits. The audio stays on your computer |
| Voice | Leave **Text to speech** empty | Free |

Each practice answer takes one chat request.

**`openrouter/free` is OpenRouter's [free models router](https://openrouter.ai/docs/guides/routing/routers/free-router).** It picks one of the free models for each request and moves to another free one if that fails. It never uses a paid model. The quality varies, because you don't choose the model.

You can choose one instead: any ID ending in `:free` from [the list](https://openrouter.ai/models?pricing=free). Each of those is run by a single company and is shared by many people, so it can be busy or refuse requests for a while. Add OpenRouter a second time with the same key, a higher **Order** and the chat model `openrouter/free`, and Evalora changes over by itself. Both share the same daily limit.

**OpenRouter's speech models aren't free without credit.** Some IDs end in `:free`, such as `fish-audio/transcribe-2-pro:free`, but OpenRouter answers "This request requires at least $0.50 in balance for audio" (error 402) until you have added some.

**Hugging Face** is a provider too, with chat models and `openai/whisper-large-v3` for speech. [Its online service isn't free](https://huggingface.co/docs/inference-providers/pricing): it needs credit on your account or a PRO subscription. The models themselves are free to run on your own computer.

Free online models may keep what you send them. Don't use them for real candidates before you have read their terms.

## Whisper on your own computer

[whisper.cpp](https://github.com/ggml-org/whisper.cpp) has a small server that Evalora can use as it is.

1. Download `whisper-bin-x64.zip` from its [releases](https://github.com/ggml-org/whisper.cpp/releases).
2. Download two files from Hugging Face: [`ggml-small-q8_0.bin`](https://huggingface.co/ggerganov/whisper.cpp/tree/main) (264 MB), which understands many languages, and [`ggml-silero-v6.2.0.bin`](https://huggingface.co/ggml-org/whisper-vad/tree/main), which finds the speech. Without the second one, Whisper invents words such as "Thank you." when nobody speaks.
3. Start it from PowerShell or a command prompt. Git Bash changes the last path, and Evalora then gets error 404.

   ```powershell
   .\whisper-server.exe -m ggml-small-q8_0.bin --vad --vad-model ggml-silero-v6.2.0.bin --suppress-nst --port 8178 --inference-path /v1/audio/transcriptions
   ```

4. Set `ALLOW_PRIVATE_AI_HOSTS=true` in `.env` and restart the Evalora server. Do this only where you trust everyone who can create an account, because it lets them point Evalora at addresses in your network.
5. Add a provider of the kind **OpenAI-compatible** with the address `http://127.0.0.1:8178/v1`, any name as the speech to text model, and a lower **Order** than your other providers.

On a 12-core laptop processor, a 20-second answer took 2.5 seconds and 440 MB of memory. The larger `ggml-large-v3-turbo-q5_0.bin` took 14 seconds.
