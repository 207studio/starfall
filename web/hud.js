(() => {
  const apiBase = window.STARFALL_API || "";
  const $ = (id) => document.getElementById(id);
  const form = $("pill-form");
  const input = $("pill-input");
  const banner = $("whisper");
  const bannerText = $("whisper-text");
  const actions = $("ask-actions");
  const yesBtn = $("confirm-yes");
  const noBtn = $("confirm-no");
  const chip = $("ctx-chip");
  const chipLabel = $("ctx-label");
  const pickBtn = $("btn-pick");
  const micBtn = $("btn-mic");
  const waveBtn = $("btn-wave");
  const tray = $("composer-tray");
  const placeholder = input.placeholder;

  const face = window.BotFace
    ? window.BotFace.mount($("bar-face"), { shape: "star", color: "#7b86eb", size: 36, state: "idle" })
    : null;
  if (window.BotFace && window.BotFace.iconSvg) $("ctx-icon").innerHTML = window.BotFace.iconSvg("star", "#606bd4");

  let turn = 0;
  let busy = false;
  let confirmId = null;
  let replyId = null;
  let fadeTimer = 0;
  let faceTimer = 0;
  let voiceOn = false;
  let lastCursorContext = null;
  let dismissedContext = "";
  let pinned = false;
  let pickTimer = 0;
  let hovering = false;

  async function api(path, body) {
    const options = body === undefined
      ? { cache: "no-store" }
      : { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) };
    const res = await fetch(`${apiBase}/v1/starfall/${path}`, options);
    const data = await res.json().catch(() => null);
    if (!res.ok || (data && data.ok === false)) {
      const error = new Error((data && data.error) || `HTTP ${res.status}`);
      error.status = res.status;
      throw error;
    }
    return data || {};
  }

  function setFace(state, settleMs) {
    clearTimeout(faceTimer);
    if (face) face.update({ state });
    if (settleMs) faceTimer = setTimeout(() => setFace(voiceOn ? "listening" : "idle"), settleMs);
  }

  function hideWhisper() {
    clearTimeout(fadeTimer);
    banner.classList.remove("show");
    actions.hidden = true;
    bannerText.textContent = "";
  }

  function showWhisper(text, fadeMs) {
    hideWhisper();
    bannerText.textContent = text;
    bannerText.scrollTop = 0;
    banner.classList.add("show");
    if (fadeMs) fadeTimer = setTimeout(hideWhisper, fadeMs);
  }

  const readingTime = (text) => Math.min(10000, 2400 + text.length * 60);

  function clearPrompts() {
    confirmId = null;
    replyId = null;
    input.placeholder = placeholder;
    yesBtn.disabled = false;
    noBtn.disabled = false;
  }

  function fail(err) {
    setFace("idle");
    showWhisper(err.status ? `처리하지 못했어요. ${err.message}` : "연결하지 못했어요. 잠시 후 다시 시도해 주세요.", 6000);
  }

  function present(data, current) {
    clearPrompts();
    if (data.state === "waiting_confirmation") {
      confirmId = data.run_id;
      showWhisper(data.answer || data.summary || "이대로 진행할까요?");
      actions.hidden = false;
      setFace("waiting");
      return;
    }
    if (data.answer) {
      showWhisper(data.answer);
      setFace("happy", 1200);
      return;
    }
    if (data.state === "waiting_human_input") {
      replyId = data.run_id;
      showWhisper(data.summary || "조금 더 알려주세요.");
      input.placeholder = "답장 보내기";
      input.focus();
      setFace("waiting");
      return;
    }
    if (data.state === "running" || data.state === "guiding") {
      showWhisper(data.summary || "진행하고 있어요...");
      setFace("working");
      follow(data.run_id, current);
      return;
    }
    const failed = data.state === "failed";
    const text = data.summary || (failed ? "끝까지 처리하지 못했어요." : "다 끝났어요.");
    showWhisper(text, readingTime(text));
    setFace(failed ? "idle" : "happy", failed ? 0 : 1200);
  }

  async function follow(runId, current, asked = 0) {
    if (!runId) return;
    while (current === turn) {
      await new Promise((resolve) => setTimeout(resolve, 600));
      const events = await api("events").catch(() => null);
      if (current !== turn) return;
      if (!Array.isArray(events)) continue;
      const done = events.find((ev) => ev.event === "run_finished" && ev.status && ev.status.run_id === runId);
      if (done) return present(done.status, current);
      const questions = events.filter((ev) => ev.event === "needs_human_input" && ev.run_id === runId);
      if (questions.length > asked) {
        return present({ state: "waiting_human_input", run_id: runId, summary: questions[questions.length - 1].prompt }, current);
      }
      const guides = events.filter((ev) => ev.event === "guide_step_changed" && ev.run_id === runId);
      if (guides.length) {
        const step = guides[guides.length - 1].step;
        showWhisper([step.title, step.hint].filter(Boolean).join("\n"));
      }
    }
  }

  async function ask(text) {
    try {
      return await api("ask", { text, context: lastCursorContext });
    } catch (err) {
      if (![404, 405, 501].includes(err.status)) throw err;
      return api("run", { goal: text, allow_reflex: true, allow_skill_cache: true });
    }
  }

  async function submit() {
    const text = input.value.trim();
    if (!text || busy) return;
    if (confirmId) {
      yesBtn.focus();
      return;
    }
    const current = ++turn;
    const runId = replyId;
    busy = true;
    input.value = "";
    clearPrompts();
    hideWhisper();
    setFace("thinking");
    try {
      if (runId) {
        const before = await api("events").catch(() => []);
        const asked = before.filter((ev) => ev.event === "needs_human_input" && ev.run_id === runId).length;
        if (current !== turn) return;
        await api("respond", { run_id: runId, answer: text });
        if (current !== turn) return;
        setFace("working");
        follow(runId, current, asked);
      } else {
        const data = await ask(text);
        if (current === turn) present(data, current);
      }
    } catch (err) {
      if (current !== turn) return;
      input.value = text;
      fail(err);
    } finally {
      if (current === turn) busy = false;
    }
  }

  async function approve(yes) {
    if (!confirmId || busy) return;
    const current = ++turn;
    const runId = confirmId;
    busy = true;
    yesBtn.disabled = true;
    noBtn.disabled = true;
    setFace(yes ? "working" : "thinking");
    try {
      const data = await api("approve", { run_id: runId, approve: yes });
      if (current !== turn) return;
      if (yes) {
        present(data, current);
      } else {
        clearPrompts();
        showWhisper("알겠어요, 취소했어요.", 2400);
        setFace("idle");
      }
      input.focus();
    } catch (err) {
      if (current !== turn) return;
      clearPrompts();
      fail(err);
    } finally {
      if (current === turn) busy = false;
    }
  }

  function showVoice(on) {
    voiceOn = on;
    micBtn.setAttribute("aria-pressed", String(on));
    waveBtn.setAttribute("aria-pressed", String(on));
    waveBtn.classList.toggle("active", on);
  }

  async function setVoice(on) {
    const current = turn;
    micBtn.disabled = true;
    waveBtn.disabled = true;
    try {
      const data = await api("audio", { source: "mic", enabled: on });
      const enabled = typeof data.mic_enabled === "boolean" ? data.mic_enabled : on;
      if (current !== turn) {
        if (enabled) await api("audio", { source: "mic", enabled: false });
        return;
      }
      showVoice(enabled);
      if (enabled) showWhisper("듣고 있어요. 편하게 말씀해 주세요...");
      else hideWhisper();
      setFace(enabled ? "listening" : "idle");
    } catch (err) {
      if (current === turn) fail(err);
    } finally {
      micBtn.disabled = false;
      waveBtn.disabled = false;
    }
  }

  function toggleVoice() {
    if (confirmId || replyId || busy) return;
    setVoice(!voiceOn);
  }

  async function loadAudio() {
    const data = await api("audio").catch(() => null);
    if (!data) return;
    const missing = data.mic_available === false;
    micBtn.disabled = missing;
    waveBtn.disabled = missing;
    showVoice(data.mic_enabled === true);
  }

  function stop() {
    turn += 1;
    busy = false;
    clearPrompts();
    hideWhisper();
    endPick();
    const wasListening = voiceOn;
    showVoice(false);
    setFace("idle");
    api("stop", {}).catch(fail);
    if (wasListening) api("audio", { source: "mic", enabled: false }).catch(fail);
  }

  const contextText = (context) => {
    if (!context) return "";
    const app = context.app_name || "";
    const title = context.title || (context.element && context.element.title) || "";
    return [app, title].filter(Boolean).join(" · ");
  };

  function showContext(context) {
    const text = contextText(context);
    lastCursorContext = text && text !== dismissedContext ? context : null;
    chip.hidden = !lastCursorContext;
    chip.title = lastCursorContext ? text : "";
    if (chipLabel.textContent !== text) chipLabel.textContent = text;
  }

  async function pollContext() {
    let delay = 600;
    if (!document.hidden && !pinned && !hovering) {
      try {
        const data = await api("cursor-context");
        const context = data.context || data;
        if (!pinned && !hovering && !/^starfall/i.test(context.app_name || "")) showContext(context);
      } catch (err) {
        showContext(null);
        if (err.status === 404) delay = 5000;
      }
    }
    setTimeout(pollContext, delay);
  }

  function endPick() {
    clearTimeout(pickTimer);
    pickTimer = 0;
    pinned = false;
    chip.classList.remove("pinned");
    pickBtn.setAttribute("aria-pressed", "false");
  }

  function togglePick() {
    if (pinned || pickTimer) {
      endPick();
      hideWhisper();
      return;
    }
    dismissedContext = "";
    pickBtn.setAttribute("aria-pressed", "true");
    if (!confirmId && !replyId) showWhisper("원하는 대상 위에 커서를 잠시 올려두세요.", 2800);
    pickTimer = setTimeout(() => {
      pickTimer = 0;
      if (!lastCursorContext) return endPick();
      pinned = true;
      chip.classList.add("pinned");
    }, 3000);
  }

  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    submit();
  });
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && (ev.isComposing || ev.keyCode === 229)) ev.preventDefault();
  });
  window.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape" || ev.repeat) return;
    ev.preventDefault();
    stop();
  });
  yesBtn.addEventListener("click", () => approve(true));
  noBtn.addEventListener("click", () => approve(false));
  micBtn.addEventListener("click", toggleVoice);
  waveBtn.addEventListener("click", toggleVoice);
  pickBtn.addEventListener("click", togglePick);
  $("ctx-clear").addEventListener("click", () => {
    dismissedContext = chipLabel.textContent;
    endPick();
    showContext(null);
  });
  tray.addEventListener("mouseenter", () => (hovering = true));
  tray.addEventListener("mouseleave", () => (hovering = false));

  loadAudio();
  pollContext();
  input.focus();
})();
