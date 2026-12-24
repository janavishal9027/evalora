// Web view features that Dioxus has no API for. Installed once as `window.evalora`.
// Every function that keeps running registers a stop function under a name, and
// `evalora.stop(name)` ends it. `bridge` is Dioxus' channel to the Rust side.
if (!window.evalora) {
  const running = new Map();
  const begin = (name, stop) => { evalora.stop(name); running.set(name, stop); };
  /** Like `begin`, but waits for the stop. Dioxus closes a bridge when its function returns. */
  const until = (name, stop) => new Promise((resolve) => begin(name, () => { stop(); resolve(); }));
  const media = { stream: null, screen: null, asking: false };
  /** Observers' connections. A shared screen is a second picture next to the camera. */
  const peers = new Map();
  const showScreen = () => {
    const track = media.screen?.getVideoTracks()[0] ?? null;
    for (const { screen, send } of peers.values()) { screen.replaceTrack(track); send({ screen: !!track }); }
  };
  const post = (bridge, message) => { try { bridge.send(message); } catch { /* the page has moved on */ } };

  const base64 = (blob) => new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(",") + 1));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
  const bytes = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  /** A recording as 16 kHz mono WAV, the one format that every speech model reads. */
  const wav = async (recording) => {
    const rate = 16000;
    const sound = await new OfflineAudioContext(1, 1, rate).decodeAudioData(await recording.arrayBuffer());
    const samples = sound.getChannelData(0);
    const size = samples.length * 2;
    const view = new DataView(new ArrayBuffer(44 + size));
    const text = (at, word) => [...word].forEach((letter, i) => view.setUint8(at + i, letter.charCodeAt(0)));
    text(0, "RIFF"); view.setUint32(4, 36 + size, true); text(8, "WAVEfmt ");
    view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
    view.setUint32(24, rate, true); view.setUint32(28, rate * 2, true);
    view.setUint16(32, 2, true); view.setUint16(34, 16, true);
    text(36, "data"); view.setUint32(40, size, true);
    samples.forEach((sample, i) => view.setInt16(44 + i * 2, Math.max(-1, Math.min(1, sample)) * 32767, true));
    return new Blob([view], { type: "audio/wav" });
  };
  const reason = (error) => ({
    NotAllowedError: "Access was blocked. Allow it for Evalora in the system's privacy settings, then try again.",
    NotFoundError: "No device was found. Connect one and try again.",
    NotReadableError: "Another program is using the device. Close it and try again.",
  })[error?.name] ?? "The device could not be started.";
  /** Resolves for each kind when all of its latest recording is there. */
  const finishing = new Map();
  /** Ends a recording. Pictures wait to be encoded, for seconds on a busy computer. MP4 keeps
      them, but a WebM file that stops at once would lose them. So it pauses first and stops
      when nothing more comes. */
  const finish = async (recorder, parts, stopped) => {
    const size = () => parts.reduce((sum, part) => sum + part.size, 0);
    if (recorder.state === "recording" && recorder.mimeType.includes("webm")) recorder.pause();
    for (let quiet = 0, tries = 0; recorder.state === "paused" && quiet < 3 && tries < 50; tries++) {
      const before = size();
      recorder.requestData();
      await evalora.wait(100);
      quiet = size() > before || before < 1000 ? 0 : quiet + 1;
    }
    if (recorder.state !== "inactive") recorder.stop();
    await stopped;
  };
  const recorderTypes = (kinds) => kinds.filter((kind) => window.MediaRecorder?.isTypeSupported(kind));
  // H.264 first: with VP8, two recordings keep a computer with four cores busy and lose pictures.
  const VIDEO = ["video/mp4;codecs=avc1.42E028,opus", "video/webm;codecs=vp8,opus", "video/webm", "video/mp4"];
  const AUDIO = ["audio/webm;codecs=opus", "audio/webm", "audio/mp4"];

  /** Texts copied inside an interview that blocks every other paste, or null. */
  let copies = null;
  const editors = new Set();
  /** Allows only what was copied inside. The code editor's frame runs a copy of this
      function, so it must not use anything from around it. */
  const guard = (copies, onCopy, onBlocked, signal) => {
    const plain = (text) => String(text ?? "").replace(/\r\n?/g, "\n").trim();
    const keep = (text) => { if (plain(text)) onCopy(plain(text)); };
    const on = (names, handler) => { for (const name of names) document.addEventListener(name, handler, { capture: true, signal }); };
    on(["copy", "cut", "dragstart"], () => {
      const box = document.activeElement;
      if (box?.value) keep(box.value.slice(box.selectionStart, box.selectionEnd));
      keep(getSelection());
    });
    // Editors put their selection on the clipboard themselves.
    const write = DataTransfer.prototype.setData;
    DataTransfer.prototype.setData = function (type, text) { if (type.startsWith("text")) keep(text); return write.call(this, type, text); };
    signal?.addEventListener("abort", () => { DataTransfer.prototype.setData = write; });
    on(["paste", "drop"], (event) => {
      const text = plain((event.clipboardData ?? event.dataTransfer)?.getData("text/plain"));
      if (!text || copies.has(text)) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      onBlocked(text.length);
    });
  };
  const copied = (text) => {
    if (!copies || copies.has(text)) return;
    copies.add(text);
    for (const editor of editors) editor.postMessage({ copied: text }, "*");
  };

  /** Reads commands from Rust until the channel or the feature ends. */
  const commands = async (bridge, handle) => {
    for (;;) {
      const command = await bridge.recv();
      if (command === "stop" || handle(command) === false) return;
    }
  };

  /** A socket that reconnects with growing delays until it is closed on purpose. */
  const socket = (url, token, on) => {
    let ws, timer, attempt = 0, closed = false;
    const open = () => {
      on.status(attempt ? "reconnecting" : "connecting");
      ws = new WebSocket(url, ["evalora", token]);
      ws.binaryType = "arraybuffer";
      ws.onopen = () => { on.status("online", attempt > 0); attempt = 0; };
      ws.onmessage = ({ data }) => on.message(typeof data === "string" ? JSON.parse(data) : data);
      ws.onclose = () => {
        if (closed) return;
        attempt += 1;
        if (attempt > 8) return on.status("offline");
        on.status("reconnecting");
        timer = setTimeout(open, Math.min(500 * 2 ** (attempt - 1), 10000));
      };
    };
    open();
    return {
      send: (data) => { if (ws.readyState === WebSocket.OPEN) ws.send(typeof data === "object" && !(data instanceof ArrayBuffer) ? JSON.stringify(data) : data); },
      close: () => { closed = true; clearTimeout(timer); ws.close(); },
    };
  };

  /** Plays speech in order: server audio when there is some, the browser's voice otherwise. */
  const speaker = (language, onPlaying) => {
    const queue = [];
    let audio = null, active = false, idle;
    const setActive = (value) => {
      clearTimeout(idle);
      if (value === active) return;
      // Sentences arrive one at a time, so a short gap is not the end.
      if (value) { active = true; onPlaying(true); }
      else idle = setTimeout(() => { active = false; onPlaying(false); }, 250);
    };
    let busy = false;
    const next = () => {
      const item = queue[0];
      if (busy || !item || (item.wants && !item.audio)) return;
      queue.shift();
      busy = true;
      setActive(true);
      const done = () => {
        if (item.over) return;
        item.over = true; busy = false;
        if (item.url) URL.revokeObjectURL(item.url);
        if (!queue.length) setActive(false);
        next();
      };
      item.cancel = () => { item.over = true; busy = false; };
      const browserVoice = () => {
        if (!window.speechSynthesis) return done();
        const words = new SpeechSynthesisUtterance(item.text);
        words.lang = language;
        words.onend = words.onerror = done;
        speechSynthesis.speak(words);
        // Some systems have no voices and never report an end.
        setTimeout(() => { if (!speechSynthesis.speaking) done(); }, 1500);
      };
      current = item;
      if (!item.audio) return browserVoice();
      item.url = URL.createObjectURL(new Blob([item.audio]));
      audio = new Audio(item.url);
      audio.onended = done;
      audio.onerror = browserVoice;
      audio.play().catch(() => { if (!item.over) browserVoice(); });
    };
    let current = null;
    return {
      say: (text, wants) => { queue.push({ text, wants, audio: null }); next(); },
      audio: (data) => { const item = queue.find((i) => i.wants && !i.audio); if (item) { item.audio = data; next(); } },
      stop: () => {
        queue.length = 0;
        current?.cancel?.();
        audio?.pause();
        window.speechSynthesis?.cancel();
        setActive(false);
      },
    };
  };

  const Recognition = window.SpeechRecognition ?? window.webkitSpeechRecognition;
  /** The web view's own speech recognition, used when the server has no provider. Most have none. */
  const recognize = (language, onText, onStart, onFail) => {
    if (!Recognition) return null;
    const recognition = new Recognition();
    let stopped = false;
    recognition.lang = language;
    recognition.continuous = true;
    recognition.onspeechstart = onStart;
    recognition.onresult = (event) => {
      for (let i = event.resultIndex; i < event.results.length; i++) {
        if (event.results[i].isFinal) onText(event.results[i][0].transcript.trim());
      }
    };
    recognition.onend = () => { if (!stopped) setTimeout(() => { if (!stopped) try { recognition.start(); } catch { /* already running */ } }, 300); };
    recognition.onerror = ({ error }) => {
      // Silence is normal. Anything else would fail again the same way.
      if (stopped || error === "no-speech" || error === "aborted") return;
      stopped = true;
      onFail();
    };
    recognition.start();
    return () => { stopped = true; recognition.stop(); };
  };

  const peerSignals = (peer, send) => {
    peer.onicecandidate = ({ candidate }) => { if (candidate) send({ candidate: candidate.toJSON() }); };
    const early = [];
    return async (data) => {
      if (data.candidate) {
        if (peer.remoteDescription) await peer.addIceCandidate(data.candidate); else early.push(data.candidate);
        return null;
      }
      await peer.setRemoteDescription(data.description);
      for (const candidate of early.splice(0)) await peer.addIceCandidate(candidate);
      return data.description.type;
    };
  };

  /** What the app remembers on this device, such as the sign-in. Android's web view
      writes localStorage to the disk only after five seconds, so closing the app
      before that would undo it. This is written at once. */
  const opened = new Promise((resolve, reject) => {
    const opening = indexedDB.open("evalora");
    opening.onupgradeneeded = () => opening.result.createObjectStore("values");
    opening.onsuccess = () => resolve(opening.result);
    opening.onerror = () => reject(opening.error);
  });
  const remembered = async (mode, action) => {
    const work = (await opened).transaction("values", mode, { durability: "strict" });
    const answer = action(work.objectStore("values"));
    await new Promise((resolve, reject) => { work.oncomplete = resolve; work.onabort = () => reject(work.error); });
    return answer.result ?? null;
  };

  /** Android's activity, in `MainActivity.kt`. Nothing listens on the other systems. */
  const tellAndroid = (message) => window.evaloraApp?.postMessage(JSON.stringify(message));

  window.evalora = {
    /** What the system hands to the app. Android's activity sends these events. */
    system: async (bridge) => {
      const link = ({ detail }) => post(bridge, { link: detail });
      const back = () => post(bridge, "back");
      window.addEventListener("evalora-link", link);
      window.addEventListener("evalora-back", back);
      tellAndroid({ do: "ready" });
      await until("system", () => { window.removeEventListener("evalora-link", link); window.removeEventListener("evalora-back", back); });
    },
    leave: () => tellAndroid({ do: "leave" }),

    stop: (name) => { const stop = running.get(name); running.delete(name); stop?.(); },

    modal: (id) => { const dialog = document.getElementById(id); if (dialog && !dialog.open) dialog.showModal(); },
    /** Keeps the newest line of a transcript in view. */
    follow: (id) => { const list = document.getElementById(id); list?.scrollTo({ top: list.scrollHeight, behavior: "smooth" }); },
    focus: (id) => document.getElementById(id)?.focus(),
    wait: (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds)),
    print: () => window.print(),
    theme: (name) => { document.documentElement.dataset.theme = name; evalora.set("theme", name); },

    get: async (key) => { try { return await remembered("readonly", (values) => values.get(key)); } catch { return null; } },
    set: async (key, value) => {
      try { await remembered("readwrite", (values) => value === null ? values.delete(key) : values.put(value, key)); } catch { /* storage is off */ }
    },

    copy: async (text) => { copied(text.trim()); try { await navigator.clipboard.writeText(text); return true; } catch { return false; } },
    /** Hands a file to the person. Resolves to where it went, or null. */
    save: async (name, type, data) => {
      if (window.evaloraApp) {
        const answer = new Promise((resolve) => { evaloraApp.onmessage = ({ data }) => resolve(data); });
        tellAndroid({ do: "save", name, type, data });
        return await answer === "saved" ? "Saved to your Downloads folder." : null;
      }
      if (/iPhone|iPad/.test(navigator.userAgent) || (navigator.userAgent.includes("Macintosh") && navigator.maxTouchPoints > 1)) {
        const files = [new File([bytes(data)], name, { type })];
        try { await navigator.share({ files }); return ""; } catch (problem) { return problem.name === "AbortError" ? "" : null; }
      }
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([bytes(data)], { type }));
      link.download = name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 10000);
      return "Saved to your Downloads folder.";
    },
    play: (id, type, data) => {
      const player = document.getElementById(id);
      if (!player) return;
      if (player.src) URL.revokeObjectURL(player.src);
      player.src = URL.createObjectURL(new Blob([bytes(data)], { type }));
      player.play().catch(() => {});
    },

    /** Asks for devices. Resolves to what is available, and never rejects. */
    openMedia: async (video, audio) => {
      const have = (kind) => media.stream?.getTracks().some((t) => t.kind === kind && t.readyState === "live") ?? false;
      let error = "";
      if (!navigator.mediaDevices) error = "This device doesn't offer a camera or microphone to apps.";
      else if ((video && !have("video")) || (audio && !have("audio"))) {
        evalora.closeMedia();
        const sound = audio && { echoCancellation: true, noiseSuppression: true, autoGainControl: true };
        const picture = video && { width: { ideal: 1280 }, height: { ideal: 720 }, facingMode: "user" };
        const ask = (constraints) => navigator.mediaDevices.getUserMedia(constraints);
        try { media.stream = await ask({ audio: sound, video: picture }); } catch (problem) {
          error = reason(problem);
          // One missing device should not take the other one with it.
          if (video && audio) {
            try { media.stream = await ask({ audio: sound }); error = `Camera: ${error}`; } catch {
              try { media.stream = await ask({ video: picture }); error = `Microphone: ${error}`; } catch { /* neither works */ }
            }
          }
        }
      }
      return { camera: have("video"), microphone: have("audio"), error };
    },
    attach: (id) => {
      const view = document.getElementById(id);
      if (view && media.stream) { view.srcObject = media.stream; view.play().catch(() => {}); }
    },
    toggle: (kind, enabled) => { for (const track of media.stream?.getTracks() ?? []) if (track.kind === kind) track.enabled = enabled; },
    closeMedia: () => {
      for (const stream of [media.stream, media.screen]) for (const track of stream?.getTracks() ?? []) track.stop();
      media.stream = media.screen = null;
    },
    /** Android offers the function, but always refuses. Phones and tablets with iOS don't have it. */
    canShare: () => !!navigator.mediaDevices?.getDisplayMedia && !/Android/.test(navigator.userAgent),
    /** Shares a screen until it ends. `whole` accepts only an entire screen. */
    shareScreen: async (bridge, { whole }) => {
      // Enough to read a screen, and little work for the computer that also runs the camera.
      const video = { frameRate: { max: 8 }, width: { max: 1920 }, height: { max: 1080 }, ...(whole && { displaySurface: "monitor" }) };
      let shared;
      media.asking = true;
      try { shared = await navigator.mediaDevices.getDisplayMedia({ video, monitorTypeSurfaces: "include" }); } catch { return post(bridge, "refused"); } finally { media.asking = false; }
      const [track] = shared.getVideoTracks();
      if (whole && (track.getSettings().displaySurface ?? "monitor") !== "monitor") {
        track.stop();
        return post(bridge, "part");
      }
      media.screen = shared;
      post(bridge, "started");
      showScreen();
      const ended = new Promise((resolve) => { track.onended = resolve; });
      await Promise.race([ended, until("screen", () => {})]);
      media.screen = null;
      showScreen();
      post(bridge, "ended");
      evalora.stop("record-screen");
      await finishing.get("screen");
      track.stop();
    },

    /** Microphone level from 0 to 1, a few times a second. */
    level: async (bridge) => {
      if (!media.stream?.getAudioTracks().length) return;
      const context = new AudioContext();
      const analyser = context.createAnalyser();
      context.createMediaStreamSource(media.stream).connect(analyser);
      const samples = new Float32Array(analyser.fftSize);
      const timer = setInterval(() => {
        analyser.getFloatTimeDomainData(samples);
        const loudness = Math.sqrt(samples.reduce((sum, s) => sum + s * s, 0) / samples.length);
        post(bridge, Math.min(1, loudness * 8));
      }, 150);
      await until("level", () => { clearInterval(timer); context.close(); });
    },

    /** The live voice conversation. */
    voice: async (bridge, { url, token, worklet, language, hears }) => {
      // Someone who muted themselves stays muted when the connection starts again.
      let quiet = media.stream?.getAudioTracks()[0]?.enabled === false, ending = null, unhear = null;
      const talk = speaker(language, (playing) => { link.send({ type: "playback", playing }); post(bridge, { type: "playback", playing }); });
      const link = socket(url, token, {
        status: (state, again) => post(bridge, { type: "connection", state, again: !!again }),
        message: (message) => {
          if (message instanceof ArrayBuffer) return talk.audio(message);
          if (message.type === "speak") talk.say(message.text, message.has_audio);
          if (message.type === "interrupt") talk.stop();
          post(bridge, message);
        },
      });
      const context = new AudioContext();
      begin("voice", () => { ending?.(); unhear?.(); talk.stop(); link.close(); context.close(); });
      if (media.stream?.getAudioTracks().length) {
        if (hears) {
          // Its text, not its address, because the web views differ in what they load from the app.
          const module = URL.createObjectURL(new Blob([worklet], { type: "text/javascript" }));
          await context.audioWorklet.addModule(module);
          URL.revokeObjectURL(module);
          const capture = new AudioWorkletNode(context, "capture", { numberOfOutputs: 0 });
          capture.port.onmessage = ({ data }) => { if (!quiet) link.send(data); };
          context.createMediaStreamSource(media.stream).connect(capture);
          context.resume();
        } else {
          unhear = recognize(language, (content) => { if (!quiet) link.send({ type: "text", content }); }, () => { talk.stop(); link.send({ type: "interrupt" }); }, () => post(bridge, { type: "unheard" }));
          if (!unhear) post(bridge, { type: "unheard" });
        }
      }
      await Promise.race([new Promise((resolve) => { ending = resolve; }), commands(bridge, (command) => {
        if (command.mute !== undefined) quiet = command.mute;
        else { talk.stop(); link.send(command); }
      })]);
    },

    /** Records audio, the camera with its sound, or the screen. Separate files, so losing
        the connection loses at most one. */
    record: async (bridge, { kind, seconds }) => {
      const video = kind !== "audio";
      const stream = kind === "screen" ? media.screen : media.stream;
      const types = recorderTypes(video ? VIDEO : AUDIO);
      if (!types.length || !stream) return post(bridge, { error: "This device can't record." });
      const tracks = stream.getTracks().filter((track) => video || track.kind === "audio");
      let on = true, over = () => {}, complete, saved = Promise.resolve();
      finishing.set(kind, new Promise((resolve) => { complete = resolve; }));
      begin(`record-${kind}`, () => { on = false; over(); });
      try {
        while (on && types.length && tracks.some((track) => track.readyState === "live")) {
          const parts = [], [type] = types;
          const recorder = new MediaRecorder(new MediaStream(tracks), { mimeType: type, videoBitsPerSecond: 600000, audioBitsPerSecond: 48000 });
          recorder.ondataavailable = ({ data }) => { if (data.size) parts.push(data); };
          // Some computers list a format that their encoder then refuses.
          recorder.onerror = () => { types.shift(); };
          const stopped = new Promise((resolve) => { recorder.onstop = resolve; });
          const ended = new Promise((resolve) => { over = resolve; });
          recorder.start();
          const timer = setTimeout(over, seconds * 1000);
          await Promise.race([ended, stopped]);
          clearTimeout(timer);
          // The next file starts while this one finishes.
          const finished = finish(recorder, parts, stopped);
          saved = saved.then(() => finished).then(async () => {
            const file = new Blob(parts);
            // A recording that ended before its first picture is only a header.
            if (file.size > 1000) post(bridge, { type, data: await base64(file) });
          });
        }
        await saved;
      } finally { complete(); }
      post(bridge, types.length ? { done: true } : { error: "This device can't record." });
    },

    /** The candidate's side of live observation: one connection per observer. */
    broadcast: async (bridge, { url, token }) => {
      let servers = [];
      const count = () => post(bridge, { observers: peers.size });
      const link = socket(url, token, {
        status: () => {},
        message: async (message) => {
          if (message.type === "ready") servers = message.ice_servers;
          if (message.type === "observer_joined") {
            const connection = new RTCPeerConnection({ iceServers: servers });
            const send = (data) => link.send({ peer: message.peer, data });
            for (const track of media.stream?.getTracks() ?? []) connection.addTrack(track, media.stream);
            // Always there, so a screen that is shared later needs no new negotiation.
            const { sender } = connection.addTransceiver("video", { direction: "sendonly" });
            peers.set(message.peer, { connection, screen: sender, send, receive: peerSignals(connection, send) });
            await connection.setLocalDescription();
            send({ description: connection.localDescription.toJSON() });
            showScreen();
            count();
          }
          if (message.type === "observer_left") {
            peers.get(message.peer)?.connection.close();
            peers.delete(message.peer);
            count();
          }
          if (message.type === "signal") await peers.get(message.peer)?.receive(message.data);
        },
      });
      await until("broadcast", () => { link.close(); for (const { connection } of peers.values()) connection.close(); peers.clear(); });
    },
    /** The observer's side. */
    observe: async (bridge, { url, token, view, screen }) => {
      let connection, receive, servers = [];
      const drop = () => { connection?.close(); connection = null; };
      const link = socket(url, token, {
        status: (state) => post(bridge, state),
        message: async (message) => {
          if (message.type === "ready") servers = message.ice_servers;
          if (message.type === "candidate_online") post(bridge, "candidate_online");
          if (message.type === "candidate_offline") { drop(); post(bridge, "candidate_offline"); }
          if (message.type !== "signal") return;
          if (typeof message.data.screen === "boolean") return post(bridge, message.data.screen ? "screen_on" : "screen_off");
          if (message.data.description) {
            drop();
            connection = new RTCPeerConnection({ iceServers: servers });
            receive = peerSignals(connection, (data) => link.send({ data }));
            // The camera and microphone belong to a stream. The screen comes alone.
            connection.ontrack = ({ streams, track }) => {
              const player = document.getElementById(streams[0] ? view : screen);
              const picture = streams[0] ?? new MediaStream([track]);
              if (player && player.srcObject !== picture) { player.srcObject = picture; player.play().catch(() => {}); }
            };
            connection.onconnectionstatechange = () => { if (connection) post(bridge, connection.connectionState); };
          }
          if (await receive?.(message.data) === "offer") {
            await connection.setLocalDescription();
            link.send({ data: { description: connection.localDescription.toJSON() } });
          }
        },
      });
      await until("observe", () => { drop(); link.close(); });
    },

    /** Reports what the web view can see. It cannot see intent. `strict` also blocks
        pasting from outside and looks for more screens. */
    monitor: async (bridge, { fullscreen, strict }) => {
      const report = (kind, detail = "") => post(bridge, { kind, detail });
      const listeners = new AbortController();
      const on = (target, name, handler) => target?.addEventListener(name, handler, { signal: listeners.signal });
      on(document, "visibilitychange", () => { if (document.hidden) report("page_hidden"); });
      // Focus moving into the code editor's frame is not leaving the page.
      on(window, "blur", () => setTimeout(() => { if (!document.hasFocus() && !document.hidden && !media.asking) report("focus_lost"); }, 200));
      if (strict) {
        const blocked = (length) => report("paste_blocked", `${length} characters`);
        copies = new Set();
        guard(copies, copied, blocked, listeners.signal);
        on(window, "evalora-blocked", ({ detail }) => blocked(detail));
        for (const editor of editors) editor.postMessage({ guard: true }, "*");
        let several = false;
        const look = () => { const now = screen.isExtended === true; if (now && !several) report("multiple_screens"); several = now; };
        look();
        const timer = setInterval(look, 10000);
        listeners.signal.addEventListener("abort", () => { clearInterval(timer); copies = null; });
      } else {
        on(document, "paste", (event) => report("paste", `${event.clipboardData?.getData("text").length ?? 0} characters`));
        on(window, "evalora-paste", (event) => report("paste", `${event.detail} characters in the code editor`));
      }
      if (fullscreen) on(document, "fullscreenchange", () => { if (!document.fullscreenElement) report("fullscreen_exit"); });
      for (const track of media.stream?.getTracks() ?? []) on(track, "ended", () => report(track.kind === "video" ? "camera_off" : "microphone_off"));
      await until("monitor", () => listeners.abort());
    },
    fullscreen: async () => { try { await document.documentElement.requestFullscreen(); return true; } catch { return false; } },
    leaveFullscreen: () => { if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); },

    /** Records one spoken answer. Sends the audio, or text when the web view recognizes speech itself. */
    dictate: async (bridge, { language, hears }) => {
      if (!hears) {
        const words = [];
        const fail = () => post(bridge, { error: "Speaking needs a speech provider, which you can add in Project Settings. Type your answer instead." });
        const end = recognize(language, (text) => { words.push(text); post(bridge, { heard: words.join(" ") }); }, () => {}, fail);
        if (!end) return fail();
        begin("dictate", end);
        await commands(bridge, () => true);
        evalora.stop("dictate");
        // The last words arrive shortly after recognition stops.
        await evalora.wait(800);
        return post(bridge, { text: words.join(" ") });
      }
      let stream;
      try { stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } }); } catch (problem) { return post(bridge, { error: reason(problem) }); }
      const [type] = recorderTypes(AUDIO);
      const parts = [];
      const recorder = new MediaRecorder(stream, { mimeType: type });
      recorder.ondataavailable = ({ data }) => parts.push(data);
      const stopped = new Promise((resolve) => { recorder.onstop = resolve; });
      const finish = () => { if (recorder.state === "recording") recorder.stop(); for (const track of stream.getTracks()) track.stop(); };
      begin("dictate", finish);
      recorder.start();
      await commands(bridge, () => true);
      finish();
      await stopped;
      const recorded = new Blob(parts, { type });
      const sound = await wav(recorded).catch(() => recorded);
      post(bridge, { type: sound.type, data: await base64(sound) });
    },
    /** Reads one text aloud. */
    say: (text, language, data) => {
      const talk = speaker(language, () => {});
      begin("say", talk.stop);
      talk.say(text, !!data);
      if (data) talk.audio(bytes(data).buffer);
    },

    /** Monaco from a CDN, in a sandboxed frame that cannot reach this page or its tokens. */
    editor: async (bridge, { id, base, code, language, dark }) => {
      const holder = document.getElementById(id);
      if (!holder) return;
      const frame = document.createElement("iframe");
      frame.sandbox = "allow-scripts";
      frame.title = "Code editor";
      frame.style.cssText = "width:100%;height:100%;border:0;display:block";
      const start = JSON.stringify({ base, code, language, dark }).replaceAll("<", "\\u003c");
      frame.srcdoc = `<!doctype html><html><body style="margin:0;height:100vh;background:${dark ? "#1e1e1e" : "#fff"}"><script src="${base}/loader.js"></scr` + `ipt><script>
        const start = ${start};
        self.MonacoEnvironment = { getWorkerUrl: () => URL.createObjectURL(new Blob(["self.MonacoEnvironment={baseUrl:'" + start.base.replace(/vs$/, "") + "'};importScripts('" + start.base + "/base/worker/workerMain.js');"], { type: "text/javascript" })) };
        require.config({ paths: { vs: start.base } });
        require(["vs/editor/editor.main"], () => {
          const editor = monaco.editor.create(document.body, { value: start.code, language: start.language, theme: start.dark ? "vs-dark" : "vs", automaticLayout: true, minimap: { enabled: false }, fontSize: 14, scrollBeyondLastLine: false, padding: { top: 12 } });
          let own = false;
          editor.onDidChangeModelContent(() => { if (!own) parent.postMessage({ code: editor.getValue() }, "*"); });
          editor.onDidPaste(({ range }) => parent.postMessage({ pasted: editor.getModel().getValueInRange(range).length }, "*"));
          let copies = null;
          addEventListener("message", ({ data }) => {
            if (data.copied) copies?.add(data.copied);
            if (data.guard && !copies) {
              copies = new Set(data.copies);
              (${guard})(copies, (copied) => { copies.add(copied); parent.postMessage({ copied }, "*"); }, (blocked) => parent.postMessage({ blocked }, "*"));
            }
            if (data.language) monaco.editor.setModelLanguage(editor.getModel(), data.language);
            if (data.code !== undefined && data.code !== editor.getValue()) { own = true; editor.setValue(data.code); own = false; }
          });
          parent.postMessage({ ready: true }, "*");
        });
      </scr` + `ipt></body></html>`;
      const failed = setTimeout(() => { evalora.stop(id); post(bridge, { failed: true }); }, 12000);
      const listen = ({ source, data }) => {
        if (source !== frame.contentWindow) return;
        if (data.ready) {
          clearTimeout(failed);
          if (copies) frame.contentWindow.postMessage({ guard: true, copies: [...copies] }, "*");
        }
        if (data.copied) copied(data.copied);
        else if (typeof data.blocked === "number") window.dispatchEvent(new CustomEvent("evalora-blocked", { detail: data.blocked }));
        else if (typeof data.pasted === "number") window.dispatchEvent(new CustomEvent("evalora-paste", { detail: data.pasted }));
        else post(bridge, data);
      };
      window.addEventListener("message", listen);
      holder.replaceChildren(frame);
      const inside = frame.contentWindow;
      editors.add(inside);
      await Promise.race([
        until(id, () => { clearTimeout(failed); editors.delete(inside); window.removeEventListener("message", listen); frame.remove(); }),
        commands(bridge, (message) => { frame.contentWindow?.postMessage(message, "*"); }),
      ]);
    },
  };
}
