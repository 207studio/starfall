(() => {
  const apiBase = window.STARFALL_API || "";
  const $ = (id) => document.getElementById(id);
  const form = $("pill-form");
  const input = $("pill-input");
  const banner = $("whisper");
  const bannerText = $("whisper-text");
  const badge = document.createElement("span");
  badge.id = "hud-progress";
  badge.hidden = true;
  badge.setAttribute("role", "status");
  badge.setAttribute("style", "align-self:flex-start;padding:2px 9px;border-radius:12px;background:var(--gold);color:var(--on-lit);font-size:12px;font-weight:650");
  banner.prepend(badge);
  const actions = $("ask-actions");
  const yesBtn = $("confirm-yes");
  const noBtn = $("confirm-no");
  const chips = $("ctx-chips");
  const runActions = $("run-actions");
  const cancelBtn = $("wait-cancel");
  const resumeBtn = $("pause-resume");
  const bridge = window.webkit?.messageHandlers?.starfallHud;
  const regionBtn = $("btn-region");
  const pickBtn = $("btn-pick");
  const undoBtn = $("btn-undo");
  const speedBtn = $("btn-speed");
  const micBtn = $("btn-mic");
  const waveBtn = $("btn-wave");
  const toolsBtn = $("btn-tools");
  const toolsPop = $("hud-tools-pop");
  const prefsBtn = $("btn-prefs");
  const prefsPop = $("hud-prefs-pop");
  const speedSeg = $("prefs-speed-seg");
  const dzRange = $("hud-dz-range");
  const dzRing = $("hud-dz-ring");
  const dzVal = $("hud-dz-val");
  const dzHint = $("hud-dz-hint");
  const restoreFocusBtn = $("hud-restore-focus");
  const sendBtn = $("btn-send");
  const tray = $("composer-tray");
  let deadzonePt = 64;
  let restoreFocus = true;
  let toolsOpen = false;
  let prefsOpen = false;
  let micHoldTimer = 0;
  let micHeld = false;
  let placeholder = input.placeholder || "별채에게 메시지 보내기";
  const speeds = [
    ["slow", "느리게", "0.5×"],
    ["normal", "보통", "1×"],
    ["fast", "빠르게", "2×"],
    ["instant", "즉시", "⚡"],
  ];
  let cursorSpeed = "normal";
  let speedChanged = false;

  const faceState = (phase) => (window.BotFace?.stateForPhase ? window.BotFace.stateForPhase(phase) : phase);
  const face = window.BotFace
    ? window.BotFace.mount($("bar-face"), { shape: "starfall", color: "#c49234", size: 36, state: faceState("idle") })
    : null;
  let turn = 0;
  let generation = 0;
  let busy = false;
  let driving = false;
  let confirmId = null;
  let replyId = null;
  let fadeTimer = 0;
  let faceTimer = 0;
  let voiceMode = null;
  let voiceSeq = 0;
  let audioTimer = 0;
  let audioPoll = null;
  let lastTranscript = -1;
  let steerSeq = 0;
  let lastEscape = null;
  let lastEscapeStop = null;
  let lastCursorContext = null;
  let selectedTargets = [];
  let request = null;
  let lastGoal = "";
  let slowTimer = 0;
  let stopping = null;
  let stopSeq = 0;
  let lastRunContext = null;
  let seenEvents = null;
  let dismissedContext = "";
  let picking = false;
  let activePickMode = null;
  let pickTimer = 0;
  let hovering = false;
  let starfallVisible = !document.hidden;
  let windowFocused = true;
  let contextTimer = 0;
  let contextPoll = null;
  let started = false;
  let cstlConnected = false;
  let bridgeSeq = 0;
  const bridgePending = new Map();

  window.__starfallBridgeReply = (id, ok, status, text) => {
    const slot = bridgePending.get(id);
    if (!slot) return;
    bridgePending.delete(id);
    clearTimeout(slot.timer);
    let data = null;
    try { data = JSON.parse(text); } catch {}
    if (ok && data && !data.error && data.ok !== false) slot.resolve(data);
    else slot.reject(Object.assign(new Error((data && data.error) || `HTTP ${status}`), { status }));
  };

  function cstlApi(method, path, body) {
    if (!bridge) return Promise.reject(new Error("no-bridge"));
    const id = ++bridgeSeq;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => cancelBridge(id), path === "/api/chat" ? 120000 : 15000);
      bridgePending.set(id, { resolve, reject, timer, current: turn });
      const message = { op: "constellation", id, method, path };
      if (body) message.body = JSON.stringify(body);
      bridge.postMessage(message);
    });
  }

  function cancelBridge(id) {
    const slot = bridgePending.get(id);
    if (!slot) return;
    clearTimeout(slot.timer);
    bridgePending.delete(id);
    bridge.postMessage({ op: "cancelBridge", id });
    slot.reject(new Error("cancelled"));
  }

  async function syncConstellationLook() {
    try {
      const state = await cstlApi("GET", "/api/state");
      cstlConnected = true;
      const look = state && state.settings && state.settings.botLook;
      if (look && face) {
        face.update({ shape: look.shape || "starfall", color: look.color || "#c49234" });
      }
      const botName = (look && look.name && look.name.trim()) || "조율자";
      const title = (look && look.title) ? `${botName} · ${look.title}에게 메시지 보내기` : `${botName}에게 메시지 보내기`;
      placeholder = title;
      if (!busy && !replyId) input.placeholder = title;
      input.setAttribute("aria-label", title);
    } catch {
      cstlConnected = false;
    }
  }

  function groundedText(text) {
    if (!selectedTargets.length) return text;
    const rows = selectedTargets.map(({ kind, app_name, window_title, title, bounds, observed_at_ms }) =>
      JSON.stringify({ kind, app_name: app_name || "", window_title: window_title || "", title: title || "", bounds, observed_at_ms }));
    return `[선택 대상 ${rows.length}건]\n${rows.join("\n")}\n${text}`;
  }

  function captureRegionAttachment(target, index) {
    const b = target && target.bounds;
    if (!bridge || !b || !(b.w > 1 && b.h > 1)) return Promise.resolve(null);
    const id = ++bridgeSeq;
    const label = target.title || `선택한 영역 ${b.w}x${b.h}`;
    const name = `${label}-${index + 1}.png`;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => cancelBridge(id), 20000);
      bridgePending.set(id, { resolve, reject, timer, current: turn });
      bridge.postMessage({ op: "captureUpload", id, x: b.x, y: b.y, w: b.w, h: b.h, name });
    }).then(data => data.id);
  }

  function resolveTargetComputer(text, computers) {
    const list = Array.isArray(computers) ? computers : [];
    const lower = text.toLowerCase();
    for (const c of list) {
      if (!c || !c.id || c.id === "local" || !c.online) continue;
      if (c.name && lower.includes(String(c.name).toLowerCase())) return c;
    }
    if (lower.includes("리눅스") || lower.includes("linux")) {
      const found = list.find((c) => c && c.online && String(c.platform || "").toLowerCase() === "linux");
      if (found) return found;
    }
    if (lower.includes("윈도우") || lower.includes("windows")) {
      const found = list.find((c) => c && c.online && String(c.platform || "").toLowerCase() === "windows");
      if (found) return found;
    }
    return { id: "local", name: "local", platform: "" };
  }

  function wantsAntigravityTransfer(text) {
    const lower = text.toLowerCase();
    const mentionsAg = ["안티그래비티", "안티그라비티", "antigravity"].some((k) => lower.includes(k));
    const mentionsMove = ["세션", "대화", "옮", "이관", "이동", "넘겨", "migrate", "transfer", "session"].some((k) => lower.includes(k));
    return mentionsAg && mentionsMove;
  }

  const utf8Length = (text) => encodeURIComponent(text).replace(/%../g, "x").length;

  function targetsAnswer(targets) {
    const clip = (value, limit = 200) => String(value || "").slice(0, limit);
    const first = targets[0];
    const rows = targets.map((t, i) => `${i + 1}. ${clip(targetLabel(t))} (${t.bounds.x},${t.bounds.y} ${t.bounds.w}x${t.bounds.h})`);
    let encoded;
    let shown = rows.length;
    do {
      const lines = rows.slice(0, shown);
      if (shown < rows.length) lines.push(`... +${rows.length - shown} more`);
      const summary = lines.join("\n");
      encoded = JSON.stringify({
        kind: "answer",
        answer: summary,
        context: {
          secure: false,
          app_name: clip(first.app_name),
          window_id: first.window_id || 0,
          window_title: clip(first.window_title),
          role: clip(first.role || first.kind || "region", 40),
          title: clip(first.title || targetLabel(first)),
          value: summary,
          bounds: first.bounds,
        },
      });
      shown -= 1;
    } while (shown > 0 && utf8Length(encoded) > 7500);
    return encoded;
  }

  async function askConstellation(text, current, before) {
    const prevBot = (before.chatMessages || []).filter((m) => m.kind === "bot" && !m.projectId).map((m) => m.id);
    const seenIds = new Set(prevBot);
    const targetComputer = resolveTargetComputer(text, before.computersState);
    const attachments = [];
    for (const [index, target] of selectedTargets.entries()) {
      progress(`화면 첨부 중 ${index + 1}/${selectedTargets.length}`);
      const id = await captureRegionAttachment(target, index).catch(() => null);
      if (current !== turn) return;
      if (!id) throw Object.assign(new Error(), { capture: true });
      attachments.push(id);
    }
    let peerSessions = [];
    if (wantsAntigravityTransfer(text)) {
      progress("안티그래비티 세션 수집 중");
      const peers = await api("peers").catch(() => []);
      if (current !== turn) return;
      if (Array.isArray(peers)) peerSessions = peers;
    }
    progress("전송 중");
    const payload = { text, computerId: targetComputer.id || "local" };
    if (attachments.length) payload.attachments = attachments;
    if (peerSessions.length) {
      const targetName = targetComputer.name || targetComputer.id || "local";
      const header = `Antigravity sessions (${peerSessions.length}) -> ${targetName}:`;
      const lines = [header];
      let used = header.length;
      for (const [i, s] of peerSessions.entries()) {
        const title = String(s.title || s.session_id || "").slice(0, 60);
        const line = `${i + 1}. [${String(s.session_id || "").slice(0, 8)}] ${title}`;
        if (used + line.length + 1 > 1600) {
          lines.push(`... +${peerSessions.length - i} more`);
          break;
        }
        lines.push(line);
        used += line.length + 1;
      }
      payload.starfallAnswer = JSON.stringify({
        kind: "answer",
        answer: lines.join("\n"),
        target_computer: { id: targetComputer.id || "local", name: targetName, platform: targetComputer.platform || "" },
      });
    } else if (selectedTargets.length) {
      payload.starfallAnswer = targetsAnswer(selectedTargets);
    } else if (lastCursorContext) {
      payload.starfallAnswer = JSON.stringify({ kind: "answer", answer: "", context: lastCursorContext });
    }
    await cstlApi("POST", "/api/chat", payload);
    if (current !== turn) return;
    clearTargets();
    progress("처리 중");
    if (runActions.hidden) showWhisper("별채가 처리하고 있어요...");
    setFace("working");
    for (let i = 0; i < 360; i += 1) {
      if (current !== turn) return null;
      await new Promise((r) => setTimeout(r, 250));
      if (current !== turn) return;
      const next = await cstlApi("GET", "/api/state").catch(() => null);
      if (current !== turn) return;
      if (!next) continue;
      const bots = (next.chatMessages || []).filter((m) => m.kind === "bot" && !m.projectId && !seenIds.has(m.id));
      if (bots.length) {
        const reply = bots[bots.length - 1];
        return { answer: reply.text || "완료했어요." };
      }
      const active = (next.liveWorkers || []).find((w) => w.phase !== "done" && w.phase !== "error" && !w.stopped);
      if (active && runActions.hidden) {
        const lastStep = Array.isArray(active.steps) && active.steps.length ? active.steps[active.steps.length - 1].text : "";
        progress(active.steps?.length ? `${active.steps.length}단계 진행 중` : "진행 중");
        const liveText = lastStep || active.title || "";
        if (liveText && bannerText.textContent !== liveText) showWhisper(liveText);
      }
    }
    return { summary: "별채 대화창에서 이어서 진행 중이에요." };
  }

  async function api(path, body, signal) {
    const options = body === undefined
      ? { cache: "no-store" }
      : { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) };
    const secret = window.STARFALL_SECRET;
    if (options.headers && typeof secret === "string" && secret) options.headers["X-Starfall-Secret"] = secret;
    if (request && ["ask", "run", "observe", "events", "respond", "approve"].includes(path)) options.signal = request.signal;
    if (signal) options.signal = signal;
    const res = await fetch(`${apiBase}/v1/starfall/${path}`, options);
    if (res.status === 204) return {};
    const data = await res.json().catch(() => null);
    if (data?.missing_permission) {
      const alternative = data.fallback === "read_only" ? "읽기 전용으로 확인해 주세요." : "직접 진행해 주세요.";
      const permission = new Map([
        ["accessibility", "손쉬운 사용"], ["screen_recording", "화면 기록"],
        ["automation", "자동화"], ["microphone", "마이크"],
      ]).get(data.missing_permission) || "시스템 접근";
      const error = new Error(`${permission} 권한이 필요해요. ${alternative}`);
      error.status = 403;
      error.permission = true;
      throw error;
    }
    if (!res.ok || !data || typeof data !== "object" || data.ok === false || data.error) {
      const error = new Error(data?.summary || data?.reason || data?.error || `HTTP ${res.status}`);
      error.status = res.status;
      throw error;
    }
    return data || {};
  }

  function showSpeed(speed) {
    const option = speeds.find(([name]) => name === speed);
    if (!option) return;
    cursorSpeed = speed;
    speedBtn.textContent = option[2];
    speedBtn.title = `커서 속도: ${option[1]}`;
    speedBtn.setAttribute("aria-label", speedBtn.title);
    speedBtn.setAttribute("data-speed", speed);
    speedSeg?.querySelectorAll?.("button[data-speed-opt]")?.forEach((b) => {
      b.setAttribute("aria-pressed", String(b.dataset.speedOpt === speed));
    });
  }

  function paintDeadzone(pt) {
    const clamped = Math.max(0, Math.min(200, Math.round(Number(pt) / 4) * 4));
    if (!Number.isFinite(clamped)) return;
    deadzonePt = clamped;
    const pct = Math.round((clamped / 200) * 100);
    const px = clamped <= 0 ? 10 : Math.round(12 + (clamped / 200) * 52);
    if (dzRange) {
      dzRange.value = String(clamped);
      dzRange.style?.setProperty?.("--pct", `${pct}%`);
    }
    if (dzRing && dzRing.style) {
      dzRing.style.width = `${px}px`;
      dzRing.style.height = `${px}px`;
      dzRing.style.opacity = clamped <= 0 ? "0.28" : "1";
    }
    if (dzVal) dzVal.textContent = clamped <= 0 ? "끄기 (0pt)" : `${clamped}pt`;
    if (dzHint) dzHint.textContent = clamped <= 0 ? "클릭·Esc 두 번으로만 멈춰요." : "원 밖으로 움직이면 멈춰요.";
  }

  function closePops() {
    toolsOpen = false;
    prefsOpen = false;
    if (toolsPop) toolsPop.hidden = true;
    if (prefsPop) prefsPop.hidden = true;
    toolsBtn?.setAttribute("aria-expanded", "false");
    prefsBtn?.setAttribute("aria-expanded", "false");
  }

  async function loadSpeed() {
    showSpeed(cursorSpeed);
    const data = await api("settings").catch(() => null);
    if (!speedChanged) showSpeed(data?.cursor_speed ?? data?.cursorSpeed);
    const dz = data?.takeover_deadzone_pt ?? data?.takeoverDeadzonePt;
    if (typeof dz === "number" && Number.isFinite(dz)) {
      paintDeadzone(dz);
      bridge?.postMessage({ op: "setTakeoverDeadzone", pt: dz });
    }
    const rf = data?.restore_focus ?? data?.restoreFocus;
    if (typeof rf === "boolean") {
      restoreFocus = rf;
      restoreFocusBtn?.setAttribute("aria-checked", String(rf));
    }
  }

  function showUndo(status) {
    if (!undoBtn) return;
    const can = Boolean(status?.can_undo);
    undoBtn.hidden = !can;
    undoBtn.disabled = !can || busy;
    const label = status?.label ? `방금 ${status.label} 되돌리기` : "방금 동작 되돌리기";
    undoBtn.title = label;
    undoBtn.setAttribute("aria-label", label);
  }

  async function refreshUndo() {
    if (!undoBtn) return;
    const data = await api("undo").catch(() => null);
    showUndo(data);
  }

  async function undoLast() {
    if (!undoBtn || busy || undoBtn.hidden) return;
    undoBtn.disabled = true;
    try {
      const res = await api("undo", {});
      showWhisper(res.summary || "방금 동작을 되돌렸어요.", 2200);
      setFace("idle");
    } catch (err) {
      showWhisper(err.message || "되돌릴 수 없어요.", 2600);
    } finally {
      refreshUndo();
    }
  }

  function cycleSpeed() {
    speedChanged = true;
    const index = speeds.findIndex(([name]) => name === cursorSpeed);
    showSpeed(speeds[(index + 1) % speeds.length][0]);
    api("settings", { cursor_speed: cursorSpeed }).catch(() => {});
  }

  function setFace(state, settleMs) {
    clearTimeout(faceTimer);
    if (face) face.update({ state: faceState(state) });
    if (settleMs) faceTimer = setTimeout(() => setFace(voiceMode ? "listening" : "idle"), settleMs);
  }

  function progress(label) {
    badge.hidden = !label;
    if (badge.textContent !== label) badge.textContent = label;
  }

  function hideWhisper() {
    clearTimeout(fadeTimer);
    banner.classList.remove("show");
    actions.hidden = true;
    runActions.hidden = true;
    bannerText.textContent = "";
  }

  function updateWhisper(text) {
    clearTimeout(fadeTimer);
    bannerText.textContent = text;
    bannerText.scrollTop = 0;
    banner.classList.add("show");
  }

  function showWhisper(text, fadeMs) {
    actions.hidden = runActions.hidden = true;
    updateWhisper(text);
    if (fadeMs) fadeTimer = setTimeout(hideWhisper, fadeMs);
  }

  const readingTime = (text) => Math.min(10000, 2400 + text.length * 60);

  function clearPrompts() {
    confirmId = null;
    replyId = null;
    if (!busy) input.placeholder = placeholder;
    yesBtn.disabled = false;
    noBtn.disabled = false;
  }

  function fail(err) {
    setFace("idle");
    if (err.permission) return showWhisper(err.message);
    if (err.capture) return showWhisper("선택 영역 이미지를 준비하지 못했어요. 다시 시도해 주세요.");
    const messages = {
      403: "보안 정책 또는 인증 확인 때문에 요청을 처리할 수 없어요.",
      409: "요청이 만료됐어요. 화면을 다시 확인해 주세요.",
      429: "요청이 많아요. 잠시 후 다시 시도해 주세요.",
    };
    showWhisper(messages[err.status] || (err.status ? "요청을 처리하지 못했어요. 잠시 후 다시 시도해 주세요." : "연결하지 못했어요. 잠시 후 다시 시도해 주세요."), 6000);
  }

  function safeSummary(summary) {
    const text = typeof summary === "string" ? summary.trim() : "";
    return text.length <= 200 && /[가-힣]/.test(text) && !/[A-Za-z{}[\]`]/.test(text) ? text : "";
  }

  function present(data, current, asked = 0, finishedSeen = 0) {
    if (current !== turn) return;
    clearPrompts();
    const uncertain = data.receipts?.find(step => step.outcome === "uncertain");
    if (uncertain) {
      lastGoal = "";
      setFace("waiting");
      showWhisper("실행 결과가 확실하지 않아요. 화면을 직접 확인해 주세요.");
      return;
    }
    if (data.state === "failed" || data.state === "error" || data.error || data.ok === false) {
      const reason = safeSummary(data.summary);
      if (!reason) return fail({ status: 500 });
      setFace("idle");
      showWhisper(reason, 6000);
      return;
    }
    if (data.state === "waiting_confirmation") {
      confirmId = data.run_id;
      showWhisper(data.answer || data.summary || "이대로 진행할까요?");
      actions.hidden = false;
      setFace("waiting");
      return;
    }
    if (data.answer) {
      clearTargets();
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
      setDriving(data.state === "running");
      progress("진행 중");
      showWhisper(data.summary || "진행하고 있어요...");
      setFace("working");
      return follow(data.run_id, current, asked, finishedSeen);
    }
    clearTargets();
    const text = data.summary || "다 끝났어요.";
    showWhisper(text, readingTime(text));
    setFace("happy", 1200);
  }

  const finishedRuns = (events, runId) => events.filter((ev) => ev.event === "run_finished" && ev.status?.run_id === runId);
  const questionsFor = (events, runId) => events.filter((ev) => ev.event === "needs_human_input" && ev.run_id === runId);

  const eventKey = (ev) => JSON.stringify(ev);

  function makeEventCursor(events, keys = null) {
    const len = events.length;
    const last = len ? events[len - 1] : null;
    const lastSeq = Number.isFinite(last?.seq) ? last.seq : null;
    return {
      list: events,
      len,
      first: len ? (keys ? keys[0] : eventKey(events[0])) : null,
      last: len ? (keys ? keys[len - 1] : eventKey(last)) : null,
      lastSeq,
      keys,
    };
  }

  function overlapLength(seen, next) {
    const m = next.length;
    const n = seen.length;
    if (!m || !n) return 0;
    const pi = new Int32Array(m);
    for (let i = 1, k = 0; i < m; i += 1) {
      while (k > 0 && next[k] !== next[i]) k = pi[k - 1];
      if (next[k] === next[i]) k += 1;
      pi[i] = k;
    }
    let q = 0;
    for (let i = Math.max(0, n - m); i < n; i += 1) {
      while (q > 0 && next[q] !== seen[i]) q = pi[q - 1];
      if (next[q] === seen[i]) q += 1;
    }
    return q;
  }

  function unseenEvents(events) {
    if (!seenEvents) return [];
    const len = events.length;
    if (!len) return [];
    const tailSeq = events[len - 1]?.seq;
    if (Number.isFinite(tailSeq) && seenEvents.lastSeq !== null) {
      if (tailSeq <= seenEvents.lastSeq) return [];
      let idx = len;
      while (idx > 0 && Number.isFinite(events[idx - 1]?.seq) && events[idx - 1].seq > seenEvents.lastSeq) idx -= 1;
      return events.slice(idx);
    }
    if (!seenEvents.len) return events;
    const firstKey = eventKey(events[0]);
    const lastKey = eventKey(events[len - 1]);
    if (len === seenEvents.len && firstKey === seenEvents.first && lastKey === seenEvents.last) return [];
    if (len > seenEvents.len && firstKey === seenEvents.first && eventKey(events[seenEvents.len - 1]) === seenEvents.last) {
      return events.slice(seenEvents.len);
    }
    const seenKeys = seenEvents.keys || (seenEvents.keys = seenEvents.list.map(eventKey));
    const nextKeys = events.map(eventKey);
    const shared = overlapLength(seenKeys, nextKeys);
    seenEvents = makeEventCursor(events, nextKeys);
    return events.slice(shared);
  }

  async function refreshEvents() {
    if (busy) return;
    const events = await api("events").catch(() => null);
    if (!busy && Array.isArray(events)) seenEvents = makeEventCursor(events);
  }

  async function watchDriving(send) {
    const current = turn;
    let live = true;
    let timer = 0;
    const poll = async () => {
      if (!live || current !== turn) return;
      const events = await api("events").catch(() => null);
      if (!live || current !== turn) return;
      if (Array.isArray(events)) {
        const change = unseenEvents(events).filter((ev) => ev.event === "drive_state_changed").pop();
        seenEvents = makeEventCursor(events, seenEvents?.list === events ? seenEvents.keys : null);
        if (change) setDriving(Boolean(change.driving));
      }
      timer = setTimeout(poll, 250);
    };
    timer = setTimeout(poll, 250);
    try {
      return await send();
    } finally {
      live = false;
      clearTimeout(timer);
    }
  }

  async function follow(runId, current, asked = 0, finishedSeen = 0) {
    if (!runId) return;
    while (current === turn) {
      await new Promise((resolve) => setTimeout(resolve, 600));
      if (current !== turn) return;
      const events = await api("events").catch(() => null);
      if (current !== turn) return;
      if (!Array.isArray(events)) continue;
      const finished = finishedRuns(events, runId);
      if (finished.length > finishedSeen) return present(finished[finished.length - 1].status, current);
      finishedSeen = finished.length;
      const questions = questionsFor(events, runId);
      if (questions.length > asked) {
        return present({ state: "waiting_human_input", run_id: runId, summary: questions[questions.length - 1].prompt }, current);
      }
      asked = questions.length;
      const guides = events.filter((ev) => ev.event === "guide_step_changed" && ev.run_id === runId);
      if (guides.length) {
        progress(`${guides.length}단계 안내 중`);
        const step = guides[guides.length - 1].step;
        showWhisper([step.title, step.hint].filter(Boolean).join("\n"));
      }
    }
  }

  async function ask(text, current) {
    if (cstlConnected) {
      const before = await cstlApi("GET", "/api/state").catch(() => null);
      if (current !== turn) return;
      if (before) return askConstellation(text, current, before);
    }
    try {
      return await watchDriving(() => api("ask", { text, context: selectedTargets.length ? null : lastCursorContext, targets: selectedTargets }));
    } catch (err) {
      if (current !== turn || ![404, 405, 501].includes(err.status)) throw err;
      return watchDriving(() => api("run", { goal: groundedText(text), allow_reflex: true, allow_skill_cache: true }));
    }
  }

  function setDriving(on) {
    if (driving === on) return;
    driving = on;
    bridge?.postMessage({ op: "setRunning", running: on });
  }

  function setRunning(running) {
    busy = running;
    if (running) input.placeholder = "진행 중 방향 수정 입력... (Esc×2 정지)";
    else if (!replyId) input.placeholder = placeholder;
    progress(running ? "확인 중" : "");
    request = running ? new AbortController() : null;
    pickBtn.disabled = regionBtn.disabled = running;
    if (undoBtn) undoBtn.disabled = running || undoBtn.hidden;
    bridge?.postMessage({ op: "setBusy", busy: running });
    if (running) {
      stopContextPoll();
    } else {
      setDriving(false);
      scheduleContextPoll(600);
      setTimeout(() => {
        refreshEvents();
        refreshUndo();
      }, 250);
    }
    clearTimeout(slowTimer);
  }

  function showRunAction(text, paused) {
    if (!paused) progress("응답 대기 중");
    showWhisper(text);
    runActions.hidden = false;
    resumeBtn.hidden = !paused;
    cancelBtn.hidden = paused;
  }

  function matchesScreen(snapshot) {
    if (!Array.isArray(snapshot.nodes)) return false;
    if (!selectedTargets.length && lastRunContext?.app_name) {
      const { app_name, window_id } = lastRunContext;
      return app_name === snapshot.app_name && (!window_id || !snapshot.window_id || window_id === snapshot.window_id);
    }
    return selectedTargets.every(target => {
      if (target.app_name && target.app_name !== snapshot.app_name) return false;
      if (target.window_id && target.window_id !== snapshot.window_id) return false;
      if (target.window_title && target.window_title !== snapshot.window_title) return false;
      if (target.kind === "region") return true;
      const sameBounds = rect => rect && ["x", "y", "w", "h"].every(k => rect[k] === target.bounds[k]);
      if (target.role === "window") return sameBounds(snapshot.window_bounds);
      return snapshot.nodes.some(node => !node.secure && sameBounds(node.bounds) && (!target.title || target.title === node.title));
    });
  }

  async function steer(text, mic = false) {
    const current = turn;
    const seq = ++steerSeq;
    const sent = await api("steer", mic ? { text, source: "mic" } : { text }).catch(() => null);
    if (current !== turn || !busy || seq !== steerSeq || confirmId || replyId) return;
    if (!sent) return updateWhisper("방향 수정을 전달하지 못했어요.");
    updateWhisper(`${mic ? "음성 방향 수정" : "방향 수정 전달됨"}: ${text}`);
  }

  async function submit(resume = false) {
    const text = resume ? lastGoal : input.value.trim();
    if (!text || stopping || picking) return;
    if (confirmId) {
      yesBtn.focus();
      return;
    }
    if (busy) {
      if (resume) return;
      input.value = "";
      return steer(text);
    }
    const current = ++turn;
    const runId = replyId;
    setRunning(true);
    if (!runId) lastGoal = text;
    if (!runId && !resume) {
      const source = selectedTargets[0] || lastCursorContext;
      lastRunContext = source && { app_name: source.app_name, window_id: source.window_id, window_title: source.window_title };
    }
    if (!resume) input.value = "";
    clearPrompts();
    showWhisper(resume ? "화면을 다시 확인하고 있어요..." : "확인하고 있어요...");
    slowTimer = setTimeout(() => {
      if (current === turn && busy) showRunAction("응답을 기다리고 있어요. 잠시만 기다리거나 취소할 수 있어요.", false);
    }, 15000);
    setFace("thinking");
    try {
      if (runId) {
        const history = await api("events").catch(() => null);
        if (current !== turn) return;
        const before = Array.isArray(history) ? history : [];
        const asked = questionsFor(before, runId).length;
        const finishedSeen = finishedRuns(before, runId).length;
        const data = await watchDriving(() => api("respond", { run_id: runId, answer: text }));
        if (current !== turn) return;
        setFace("working");
        clearTimeout(slowTimer);
        if (data?.status) await present(data.status, current, asked, finishedSeen);
        else await follow(runId, current, asked, finishedSeen);
      } else {
        if (resume) {
          const snapshot = await api("observe");
          if (current !== turn) return;
          if (!matchesScreen(snapshot)) {
            input.value = text;
            showWhisper("선택한 대상을 확인할 수 없어요. 화면을 다시 선택해 주세요.");
            setFace("idle");
            return;
          }
          lastCursorContext = null;
          renderChips();
        }
        const data = await ask(text, current);
        if (current !== turn) return;
        clearTimeout(slowTimer);
        if (data) await present(data, current);
        else clearTargets();
      }
    } catch (err) {
      if (current !== turn) return;
      input.value = text;
      fail(err);
    } finally {
      if (current === turn) { clearTimeout(slowTimer); setRunning(false); }
    }
  }

  async function approve(yes) {
    if (!confirmId || busy) return;
    const current = ++turn;
    const runId = confirmId;
    setRunning(true);
    if (yes) setDriving(true);
    yesBtn.disabled = true;
    noBtn.disabled = true;
    setFace(yes ? "working" : "thinking");
    try {
      const data = await api("approve", { run_id: runId, approve: yes });
      if (current !== turn) return;
      if (yes) {
        await present(data, current);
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
      if (current === turn) { clearTimeout(slowTimer); setRunning(false); }
    }
  }

  function readTranscript(data, live) {
    if (!Array.isArray(data?.transcript)) return;
    const segments = data.transcript.filter(seg => Number.isFinite(seg?.ended_at_ms) &&
      (!seg.source || seg.source === "mic") && typeof seg.text === "string" && seg.text.trim());
    segments.sort((a, b) => a.ended_at_ms - b.ended_at_ms);
    for (const seg of segments) {
      if (seg.ended_at_ms <= lastTranscript) continue;
      lastTranscript = seg.ended_at_ms;
      if (!live || confirmId || stopping || picking) continue;
      const text = seg.text.trim();
      if (busy) steer(text, true);
      else {
        input.value = text;
        if (voiceMode === "wave") submit();
      }
    }
  }

  async function pollAudio() {
    const poll = new AbortController();
    audioPoll = poll;
    const data = await api("audio", undefined, poll.signal).catch(() => null);
    if (poll.signal.aborted || !voiceMode) return;
    audioPoll = null;
    if (data?.mic_enabled === false) return showVoice(null);
    readTranscript(data, true);
    audioTimer = setTimeout(pollAudio, 1200);
  }

  function showVoice(mode) {
    voiceMode = mode;
    micBtn.setAttribute("aria-pressed", String(mode === "mic"));
    waveBtn.setAttribute("aria-pressed", String(mode === "wave"));
    waveBtn.classList.toggle("active", mode === "wave");
    clearTimeout(audioTimer);
    audioPoll?.abort();
    audioPoll = null;
    if (mode) audioTimer = setTimeout(pollAudio, 1200);
  }

  async function toggleVoice(mode) {
    if (voiceMode && voiceMode !== mode) return showVoice(mode);
    const on = !voiceMode;
    if (on && (confirmId || replyId)) return;
    const seq = ++voiceSeq;
    if (!on) showVoice(null);
    micBtn.disabled = true;
    waveBtn.disabled = true;
    try {
      const data = await api("audio", { source: "mic", enabled: on });
      const enabled = typeof data.mic_enabled === "boolean" ? data.mic_enabled : on;
      if (seq !== voiceSeq) {
        if (enabled) await api("audio", { source: "mic", enabled: false });
        return;
      }
      readTranscript(data, false);
      showVoice(enabled ? mode : null);
      if (busy || confirmId || replyId) return;
      if (enabled) showWhisper("듣고 있어요. 편하게 말씀해 주세요...");
      else hideWhisper();
      setFace(enabled ? "listening" : "idle");
    } catch (err) {
      if (seq === voiceSeq && !confirmId && !replyId) {
        if (busy) updateWhisper(err.permission ? err.message : "마이크 설정을 변경하지 못했어요.");
        else fail(err);
      }
    } finally {
      micBtn.disabled = false;
      waveBtn.disabled = false;
    }
  }

  async function loadAudio() {
    const seq = voiceSeq;
    const data = await api("audio").catch(() => null);
    if (!data || seq !== voiceSeq) return;
    const missing = data.mic_available === false;
    micBtn.disabled = missing;
    waveBtn.disabled = missing;
    readTranscript(data, false);
    showVoice(data.mic_enabled === true ? "mic" : null);
  }

  function stop(paused = false) {
    const previous = turn++;
    request?.abort();
    for (const [id, slot] of bridgePending) {
      if (slot.current === previous) cancelBridge(id);
    }
    setRunning(false);
    clearPrompts();
    hideWhisper();
    const wasListening = voiceMode;
    voiceSeq += 1;
    showVoice(null);
    setFace(paused ? "waiting" : "idle");
    if (wasListening) api("audio", { source: "mic", enabled: false }).catch(() => {});
    if (paused) {
      showRunAction("사용자 입력이 감지되어 멈췄어요. 재개하면 화면을 다시 확인한 뒤 이어갑니다.", true);
      resumeBtn.disabled = true;
    }
    const seq = ++stopSeq;
    stopping = api("stop", {}).then(() => {
      if (seq === stopSeq) resumeBtn.disabled = false;
    }).catch(() => {
      if (seq !== stopSeq) return;
      lastEscapeStop = null;
      showWhisper("중지를 확인하지 못했어요. 작업 상태를 확인해 주세요.");
    }).finally(() => {
      if (seq === stopSeq) stopping = null;
    });
  }

  function clearAnnotations() {
    api("overlay", { type: "clear_annotations" }).catch(() => {});
  }

  window.__starfallDoubleEsc = (gen) => {
    if (Number.isSafeInteger(gen)) {
      if (gen <= generation) return;
      generation = gen;
    }
    const now = Date.now();
    const stopped = lastEscapeStop?.turn === turn && now - lastEscapeStop.at <= 400 && !voiceMode;
    if (stopped && lastEscapeStop.emergency) return;
    clearAnnotations();
    if (!stopped) stop();
    lastEscapeStop = { turn, at: now, emergency: true };
    tray.hidden = false;
    showWhisper("긴급 정지 (Esc×2)");
  };

  window.__starfallUserIntervened = (id = generation + 1) => {
    if (!Number.isSafeInteger(id) || id <= generation) return;
    generation = id;
    if (driving) stop(true);
  };

  function targetLabel(target) {
    if (target.kind === "region") return `선택한 영역 ${target.bounds.w}×${target.bounds.h}`;
    return [target.app_name, target.title || target.window_title || target.role].filter(Boolean).join(" · ");
  }

  function renderChips() {
    const pinned = selectedTargets.length > 0;
    const targets = pinned ? selectedTargets : lastCursorContext ? [lastCursorContext] : [];
    chips.replaceChildren();
    targets.forEach((target, index) => {
      const chip = document.createElement("button");
      chip.type = "button";
      chip.className = pinned ? "att-pill pinned" : "att-pill";
      const label = document.createElement("span");
      label.className = "ctx-label";
      label.textContent = chip.title = targetLabel(target);
      const remove = document.createElement("span");
      remove.setAttribute("aria-hidden", "true");
      remove.className = "x-btn";
      remove.textContent = "×";
      chip.setAttribute("aria-label", `${chip.title} 빼기`);
      chip.addEventListener("click", () => {
        if (busy) return;
        if (pinned) removeTarget(index);
        else {
          dismissedContext = chip.title;
          lastCursorContext = null;
          renderChips();
        }
        input.focus();
      });
      chip.append(label, remove);
      chips.append(chip);
    });
    chips.scrollLeft = chips.scrollWidth;
  }

  function removeTarget(index) {
    if (index === selectedTargets.length - 1) selectedTargets.pop();
    else selectedTargets.splice(index, 1);
    bridge?.postMessage({ op: "removeTarget", index });
    renderChips();
    if (!selectedTargets.length) scheduleContextPoll(600);
  }

  function clearTargets() {
    if (!selectedTargets.length) return;
    selectedTargets = [];
    bridge?.postMessage({ op: "clearTargets" });
    renderChips();
    scheduleContextPoll(600);
  }

  window.__starfallTargets = (targets, preview) => {
    picking = preview;
    if (!preview) input.focus();
    selectedTargets = targets.filter(target => !target.secure);
    lastCursorContext = null;
    const regionMode = activePickMode === "pickRegion";
    pickBtn.setAttribute("aria-pressed", String(preview && !regionMode));
    regionBtn.setAttribute("aria-pressed", String(preview && regionMode));
    if (!preview) activePickMode = null;
    renderChips();
    if (preview || selectedTargets.length) stopContextPoll();
    else scheduleContextPoll(600);
  };

  function startPick(op) {
    if (busy || picking || confirmId || replyId) return;
    if (bridge) {
      activePickMode = op;
      bridge.postMessage({ op });
      return;
    }
    if (op === "pickRegion") {
      showWhisper("영역 드래그는 데스크톱 Starfall 오버레이에서 사용할 수 있어요.", 3000);
      return;
    }
    if (pickTimer) return;
    pickBtn.setAttribute("aria-pressed", "true");
    showWhisper("원하는 대상 위에 커서를 잠시 올려두세요.", 2800);
    const current = turn;
    pickTimer = setTimeout(async () => {
      const data = await api("cursor-context").catch(() => null);
      const context = data?.context || data;
      pickTimer = 0;
      pickBtn.setAttribute("aria-pressed", "false");
      if (current !== turn || !context?.bounds || context.secure) return;
      const { app_name, window_id, window_title, title, role, bounds } = context;
      const target = { kind: "element", app_name, window_id, window_title, title, role, bounds, observed_at_ms: Date.now() };
      window.__starfallTargets([...selectedTargets, target], false);
    }, 3000);
  }

  const isVisible = () => starfallVisible && !document.hidden;
  const canPollContext = () => isVisible() && windowFocused && !busy && !picking && !selectedTargets.length && !hovering;

  function stopContextPoll() {
    clearTimeout(contextTimer);
    contextTimer = 0;
    contextPoll?.abort();
    contextPoll = null;
  }

  function scheduleContextPoll(delay = 600) {
    clearTimeout(contextTimer);
    contextTimer = 0;
    if (!canPollContext() || contextPoll) return;
    contextTimer = setTimeout(pollContext, delay);
  }

  function syncVisibility() {
    const visible = isVisible();
    window.BotFace?.setVisible?.(visible);
    if (!visible) {
      stopContextPoll();
    } else if (started && canPollContext() && !contextTimer && !contextPoll) {
      pollContext();
    }
  }

  window.__starfallVisible = (visible) => {
    const next = Boolean(visible);
    if (next) windowFocused = true;
    if (starfallVisible === next) {
      if (next && started && canPollContext() && !contextTimer && !contextPoll) pollContext();
      return;
    }
    starfallVisible = next;
    syncVisibility();
  };

  async function pollContext() {
    contextTimer = 0;
    if (!seenEvents) refreshEvents();
    if (!canPollContext() || contextPoll) return;
    const current = turn;
    let delay = 600;
    const poll = new AbortController();
    contextPoll = poll;
    let context = null;
    try {
      const data = await api("cursor-context", undefined, poll.signal);
      if (poll.signal.aborted) return;
      const found = data.context || data;
      if (!found.secure && !/^starfall/i.test(found.app_name || "") && targetLabel(found) !== dismissedContext) context = found;
    } catch (err) {
      if (poll.signal.aborted) return;
      if (err.permission || err.status === 404) delay = 5000;
    } finally {
      if (contextPoll === poll) contextPoll = null;
    }
    if (canPollContext() && current === turn) {
      const changed = (context && targetLabel(context)) !== (lastCursorContext && targetLabel(lastCursorContext));
      lastCursorContext = context;
      if (changed) renderChips();
    }
    if (canPollContext()) scheduleContextPoll(delay);
  }

  form.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0 || ev.target?.closest?.("input, button, a, textarea, select")) return;
    ev.preventDefault();
    bridge?.postMessage({ op: "drag" });
  });
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    submit();
  });
  input.addEventListener("keydown", (ev) => {
    if (ev.key !== "Enter" || ev.isComposing || ev.keyCode === 229) return;
    ev.preventDefault();
    if (!ev.repeat) submit();
  });
  document.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape") {
      lastEscape = null;
      return;
    }
    if (ev.repeat || ev.isComposing) return;
    const now = ev.timeStamp ?? Date.now();
    if (lastEscape !== null && now >= lastEscape && now - lastEscape <= 400) {
      lastEscape = null;
      ev.preventDefault();
      ev.stopPropagation?.();
      window.__starfallDoubleEsc();
    } else {
      lastEscape = now;
    }
  });
  window.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape" || ev.repeat || ev.isComposing) return;
    ev.preventDefault();
    if (pickTimer) {
      clearTimeout(pickTimer);
      pickTimer = 0;
      pickBtn.setAttribute("aria-pressed", "false");
      if (!busy) turn += 1;
    }
    if (toolsOpen || prefsOpen) {
      closePops();
      return;
    }
    if (picking) {
      bridge?.postMessage({ op: "restoreFocus" });
    } else if (busy || confirmId || replyId || voiceMode) {
      stop();
      lastEscapeStop = { turn, at: Date.now(), emergency: false };
    } else if (selectedTargets.length) {
      removeTarget(selectedTargets.length - 1);
      showWhisper("최근 선택을 뺐어요", 1600);
    } else {
      hideWhisper();
      input.blur();
      if (bridge) bridge.postMessage({ op: "restoreFocus" });
      else tray.hidden = true;
    }
  });
  yesBtn.addEventListener("click", () => approve(true));
  noBtn.addEventListener("click", () => approve(false));
  undoBtn?.addEventListener("click", undoLast);
  speedBtn.addEventListener("click", cycleSpeed);
  toolsBtn?.addEventListener("click", () => {
    const open = !toolsOpen;
    closePops();
    toolsOpen = open;
    if (toolsPop) toolsPop.hidden = !open;
    toolsBtn.setAttribute("aria-expanded", String(open));
  });
  prefsBtn?.addEventListener("click", () => {
    const open = !prefsOpen;
    closePops();
    prefsOpen = open;
    if (prefsPop) prefsPop.hidden = !open;
    prefsBtn.setAttribute("aria-expanded", String(open));
    if (open) loadSpeed();
  });
  speedSeg?.addEventListener("click", (ev) => {
    const btn = ev.target?.closest?.("button[data-speed-opt]");
    if (!btn) return;
    speedChanged = true;
    showSpeed(btn.dataset.speedOpt);
    api("settings", { cursor_speed: cursorSpeed }).catch(() => {});
  });
  dzRange?.addEventListener("input", () => paintDeadzone(dzRange.value));
  dzRange?.addEventListener("change", () => {
    paintDeadzone(dzRange.value);
    bridge?.postMessage({ op: "setTakeoverDeadzone", pt: deadzonePt });
    api("settings", { takeover_deadzone_pt: deadzonePt }).catch(() => {});
  });
  restoreFocusBtn?.addEventListener("click", () => {
    restoreFocus = !restoreFocus;
    restoreFocusBtn.setAttribute("aria-checked", String(restoreFocus));
    api("settings", { restore_focus: restoreFocus }).catch(() => {});
  });
  micBtn.addEventListener("pointerdown", () => {
    micHeld = false;
    clearTimeout(micHoldTimer);
    micHoldTimer = setTimeout(() => { micHeld = true; toggleVoice("wave"); }, 420);
  });
  const clearMicHold = () => clearTimeout(micHoldTimer);
  micBtn.addEventListener("pointerup", clearMicHold);
  micBtn.addEventListener("pointercancel", clearMicHold);
  micBtn.addEventListener("click", () => {
    if (micHeld) { micHeld = false; return; }
    toggleVoice("mic");
  });
  waveBtn.addEventListener("click", () => { closePops(); toggleVoice("wave"); });
  cancelBtn.addEventListener("click", () => {
    clearAnnotations();
    stop();
  });
  resumeBtn.addEventListener("click", () => submit(true));
  regionBtn.addEventListener("click", () => { closePops(); startPick("pickRegion"); });
  pickBtn.addEventListener("click", () => { closePops(); startPick("pickTarget"); });
  const syncSendBtn = () => {
    if (sendBtn) sendBtn.disabled = !busy && !String(input.value || "").trim();
  };
  input.addEventListener("input", syncSendBtn);
  syncSendBtn();
  tray.addEventListener("mouseenter", () => {
    hovering = true;
    stopContextPoll();
  });
  tray.addEventListener("mouseleave", () => {
    hovering = false;
    scheduleContextPoll(600);
  });
  document.addEventListener("visibilitychange", syncVisibility);
  window.addEventListener("focus", () => {
    windowFocused = true;
    if (started && canPollContext() && !contextTimer && !contextPoll) pollContext();
  });
  window.addEventListener("blur", () => {
    windowFocused = false;
    stopContextPoll();
  });
  window.addEventListener("mousemove", () => {
    if (started && isVisible() && !windowFocused) windowFocused = true;
    if (started && canPollContext() && !contextTimer && !contextPoll) pollContext();
  });
  window.addEventListener("unload", () => {
    voiceSeq += 1;
    showVoice(null);
    stopContextPoll();
  });

  window.__starfallFocus = () => {
    tray.hidden = false;
    windowFocused = true;
    if (!picking) input.focus();
    if (started && canPollContext() && !contextTimer && !contextPoll) pollContext();
  };
  closePops();
  window.__starfallFocus();
  loadSpeed();
  loadAudio();
  syncConstellationLook();
  started = true;
  pollContext();
})();
