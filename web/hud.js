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
  const regionBtn = $("btn-region");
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
  let selectedRegion = null;
  let dismissedContext = "";
  let pinned = false;
  let pickTimer = 0;
  let hovering = false;
  let cstlConnected = false;
  let bridgeSeq = 0;
  const bridgePending = new Map();

  window.__starfallBridgeReply = (id, ok, status, text) => {
    const slot = bridgePending.get(id);
    if (!slot) return;
    bridgePending.delete(id);
    let data = null;
    try { data = JSON.parse(text); } catch {}
    if (ok) slot.resolve(data || {});
    else slot.reject(Object.assign(new Error((data && data.error) || `HTTP ${status}`), { status }));
  };

  function cstlApi(method, path, body) {
    const bridge = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.starfallHud;
    if (!bridge) return Promise.reject(new Error("no-bridge"));
    const id = ++bridgeSeq;
    return new Promise((resolve, reject) => {
      bridgePending.set(id, { resolve, reject });
      bridge.postMessage({ op: "constellation", id, method, path, body: body ? JSON.stringify(body) : undefined });
      setTimeout(() => {
        if (!bridgePending.has(id)) return;
        bridgePending.delete(id);
        reject(new Error("timeout"));
      }, 15000);
    });
  }

  async function syncConstellationLook() {
    try {
      const state = await cstlApi("GET", "/api/state");
      cstlConnected = true;
      const look = state && state.settings && state.settings.botLook;
      if (look && face) {
        face.update({ shape: look.shape || "star", color: look.color || "#7b86eb" });
      }
      const title = (look && look.title) ? `키위 · ${look.title}에게 메시지 보내기` : "키위에게 메시지 보내기";
      input.placeholder = title;
      input.setAttribute("aria-label", title);
    } catch {
      cstlConnected = false;
    }
  }

  async function askConstellation(text, current) {
    const before = await cstlApi("GET", "/api/state");
    const prevBot = (before.chatMessages || []).filter((m) => m.kind === "bot" && !m.projectId).map((m) => m.id);
    const seenIds = new Set(prevBot);
    const regionNote = selectedRegion ? `[선택한 화면 영역: x=${selectedRegion.x}, y=${selectedRegion.y}, w=${selectedRegion.w}, h=${selectedRegion.h}]\n` : "";
    const payload = { text: `${regionNote}${text}`, computerId: "local" };
    if (lastCursorContext && !selectedRegion) {
      payload.starfallAnswer = JSON.stringify({ kind: "answer", answer: "", context: lastCursorContext });
    }
    await cstlApi("POST", "/api/chat", payload);
    clearRegion(false);
    showWhisper("별채가 처리하고 있어요...");
    setFace("working");
    for (let i = 0; i < 120; i += 1) {
      if (current !== turn) return null;
      await new Promise((r) => setTimeout(r, 700));
      const next = await cstlApi("GET", "/api/state").catch(() => null);
      if (!next || current !== turn) return null;
      const bots = (next.chatMessages || []).filter((m) => m.kind === "bot" && !m.projectId && !seenIds.has(m.id));
      if (bots.length) {
        const reply = bots[bots.length - 1];
        return { answer: reply.text || "완료했어요." };
      }
    }
    return { summary: "별채 대화창에서 이어서 진행 중이에요." };
  }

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

  async function ask(text, current) {
    if (cstlConnected) {
      try {
        const reply = await askConstellation(text, current);
        if (reply) return reply;
      } catch {}
    }
    const region = selectedRegion ? { x: selectedRegion.x, y: selectedRegion.y, w: selectedRegion.w, h: selectedRegion.h } : undefined;
    try {
      return await api("ask", { text, context: lastCursorContext, region });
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
        const data = await ask(text, current);
        if (current === turn && data) present(data, current);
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
    clearRegion(true);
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
    if (selectedRegion) return;
    const text = contextText(context);
    lastCursorContext = text && text !== dismissedContext ? context : null;
    chip.hidden = !lastCursorContext;
    chip.title = lastCursorContext ? text : "";
    if (chipLabel.textContent !== text) chipLabel.textContent = text;
  }

  function clearRegion(dismissOverlay = true) {
    if (!selectedRegion) return;
    selectedRegion = null;
    pinned = false;
    chip.classList.remove("pinned");
    if (regionBtn) regionBtn.setAttribute("aria-pressed", "false");
    chip.hidden = true;
    chipLabel.textContent = "";
    if (dismissOverlay) api("overlay", { type: "dismiss" }).catch(() => {});
  }

  function applyRegion(region) {
    if (!region || !region.w || !region.h) return;
    endPick();
    selectedRegion = region;
    pinned = true;
    const label = `선택한 영역 ${region.w}×${region.h}`;
    chip.hidden = false;
    chip.classList.add("pinned");
    chip.title = `${label} (${region.x}, ${region.y})`;
    chipLabel.textContent = label;
    if (regionBtn) regionBtn.setAttribute("aria-pressed", "true");
    if (region.display) {
      api("overlay", {
        type: "guide",
        display: region.display,
        step: {
          index: 0,
          total: 1,
          rect: { x: region.x, y: region.y, w: region.w, h: region.h },
          title: "선택한 영역",
          hint: "이 영역에 대해 물어보거나 작업을 부탁하세요",
          advance_on: "manual_next",
        },
      }).catch(() => {});
    }
    showWhisper("영역을 지정했어요. 무엇을 도와드릴까요?", 2600);
    input.focus();
  }

  window.__starfallRegionSelected = applyRegion;
  window.__starfallRegionCancelled = () => {
    if (regionBtn) regionBtn.setAttribute("aria-pressed", String(Boolean(selectedRegion)));
    input.focus();
  };

  function startRegionPick() {
    if (selectedRegion) {
      clearRegion(true);
      hideWhisper();
      return;
    }
    const bridge = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.starfallHud;
    if (!bridge) {
      showWhisper("영역 드래그는 데스크톱 Starfall 오버레이에서 사용할 수 있어요.", 3000);
      return;
    }
    endPick();
    if (regionBtn) regionBtn.setAttribute("aria-pressed", "true");
    bridge.postMessage({ op: "pickRegion" });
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
  if (regionBtn) regionBtn.addEventListener("click", startRegionPick);
  pickBtn.addEventListener("click", togglePick);
  $("ctx-clear").addEventListener("click", () => {
    dismissedContext = chipLabel.textContent;
    clearRegion(true);
    endPick();
    showContext(null);
  });
  tray.addEventListener("mouseenter", () => (hovering = true));
  tray.addEventListener("mouseleave", () => (hovering = false));

  loadAudio();
  syncConstellationLook();
  pollContext();
  input.focus();
})();
