(() => {
  const apiBase = window.STARFALL_API || "";
  const $ = (id) => document.getElementById(id);
  const goalInput = $("goal-input");
  const modeSelect = $("mode-select");
  const runBtn = $("run-btn");
  const stopBtn = $("stop-btn");
  const starMark = $("star-mark");
  const phasePill = $("phase-pill");
  const statusText = $("status-text");
  const eventFeed = $("event-feed");
  const healthDot = $("health-dot");
  const healthLabel = $("health-label");
  const healthPill = $("health-pill");
  const audioButtons = [$("mic-btn"), $("loopback-btn")];
  const guideCard = $("guide-card");
  const promptCard = $("prompt-card");
  const confirmRow = $("confirm-row");
  const replyRow = $("reply-row");
  const replyInput = $("reply-input");
  const promptButtons = [$("approve-btn"), $("reject-btn"), $("reply-btn")];

  const phases = { idle: "Idle", running: "Running", waiting: "Waiting" };
  let phase = "idle";
  let run = null;

  async function api(path, body) {
    const options = body === undefined
      ? { cache: "no-store" }
      : { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) };
    const res = await fetch(`${apiBase}/v1/starfall/${path}`, options);
    const data = await res.json().catch(() => null);
    if (!res.ok) throw new Error((data && data.error) || `HTTP ${res.status}`);
    return data || {};
  }

  function setPhase(next, label) {
    phase = next;
    runBtn.classList.toggle("hidden", next !== "idle");
    stopBtn.classList.toggle("hidden", next === "idle");
    starMark.classList.toggle("active", next === "running");
    phasePill.textContent = phases[next];
    if (label) statusText.textContent = label;
    if (next !== "waiting") promptCard.classList.add("hidden");
  }

  function pushLine(text) {
    const li = document.createElement("li");
    li.textContent = text;
    eventFeed.prepend(li);
    while (eventFeed.children.length > 30) {
      eventFeed.removeChild(eventFeed.lastChild);
    }
  }

  function showGuide(step) {
    const total = step ? step.total : 0;
    const position = step ? Math.min(step.index + 1, total) : 0;
    $("guide-count").textContent = step ? `Step ${position} / ${total}` : "Guide";
    $("guide-title").textContent = step ? step.title : "Waiting for steps...";
    $("guide-hint").textContent = step ? step.hint : "";
    $("guide-progress").max = total || 1;
    $("guide-progress").value = position;
    guideCard.classList.remove("hidden");
  }

  async function dismissGuide() {
    if (run) run.guideDismissed = true;
    guideCard.classList.add("hidden");
    try {
      await api("overlay", { type: "dismiss" });
    } catch (err) {
      pushLine(`[guide] dismiss failed: ${err.message}`);
    }
  }

  const tagOf = (via) => (via === "reflex" || via === "skill_cache" ? "reflex" : "planner");

  function handleEvent(current, ev) {
    switch (ev.event) {
      case "step_planned":
        pushLine(`[${tagOf(ev.via)}] ${ev.step_index + 1}. ${ev.action.action.replace(/_/g, " ")}`);
        break;
      case "step_executed":
        pushLine(`[${tagOf(ev.telemetry.via)}] ${ev.telemetry.ok ? "ok" : "failed"}: ${ev.detail}`);
        break;
      case "safety_decision":
        pushLine(`[safety] ${ev.verdict.action}: ${ev.verdict.reason || ev.verdict.rule_id}`);
        break;
      case "needs_human_input":
        current.prompt = ev.prompt;
        pushLine(`[safety] input needed: ${ev.prompt}`);
        break;
      case "guide_step_changed":
        if (!current.guideDismissed) showGuide(ev.step);
        current.guided = true;
        pushLine(`[guide] ${ev.step.title}`);
        break;
      case "guide_advanced":
        pushLine(`[guide] advanced to step ${ev.to_index + 1}`);
        break;
      case "run_finished":
        if (!current.pending) applyStatus(current, ev.status);
        break;
    }
  }

  const runIdOf = (ev) => ev.run_id || (ev.status && ev.status.run_id);

  async function pollEvents(current) {
    const events = await api("events").catch(() => null);
    if (current !== run || !Array.isArray(events)) return;
    const counts = new Map();
    for (const ev of events) {
      if (
        ev.event === "run_started" &&
        current.ids.size === 0 &&
        !current.old.has(ev.run_id) &&
        ev.goal === current.goal &&
        ev.mode === current.mode
      ) {
        current.ids.add(ev.run_id);
      }
      if (!current.ids.has(runIdOf(ev))) continue;
      const key = JSON.stringify(ev);
      const count = (counts.get(key) || 0) + 1;
      counts.set(key, count);
      if (count <= (current.seen.get(key) || 0)) continue;
      current.seen.set(key, count);
      handleEvent(current, ev);
      if (current !== run) return;
    }
  }

  function startPolling(current) {
    const token = ++current.poll;
    const tick = async () => {
      if (current !== run || token !== current.poll || phase !== "running") return;
      await pollEvents(current);
      setTimeout(tick, 400);
    };
    setTimeout(tick, 400);
  }

  function showPrompt(current, status) {
    const confirm = status.state === "waiting_confirmation";
    current.waitingId = status.run_id;
    $("prompt-text").textContent = current.prompt || status.summary || (confirm ? "Approve this action?" : "Input needed");
    confirmRow.classList.toggle("hidden", !confirm);
    replyRow.classList.toggle("hidden", confirm);
    promptButtons.forEach((button) => (button.disabled = false));
    replyInput.value = "";
    setPhase("waiting", confirm ? "Waiting for approval" : "Waiting for your reply");
    promptCard.classList.remove("hidden");
    if (!confirm) replyInput.focus();
  }

  function applyStatus(current, status) {
    if (status.state === "waiting_confirmation" || status.state === "waiting_human_input") {
      showPrompt(current, status);
      return;
    }
    if (status.state === "running" || status.state === "guiding") {
      if (phase !== "running") {
        setPhase("running", status.summary);
        startPolling(current);
      }
      return;
    }
    if (current.mode === "guide" && !current.guided) guideCard.classList.add("hidden");
    setPhase("idle", status.summary || status.state || "Done");
    pushLine(`Result: ${status.state || "ok"} (${status.steps_taken || 0} steps)`);
    loadDoctor();
  }

  async function settle(current, data) {
    if (data.run_id) current.ids.add(data.run_id);
    await pollEvents(current);
    if (current !== run) return;
    current.pending = false;
    applyStatus(current, data);
  }

  async function runGoal() {
    const goal = goalInput.value.trim();
    if (!goal || phase !== "idle") return;
    const mode = modeSelect.value;
    const current = { goal, mode, ids: new Set(), old: new Set(), seen: new Map(), poll: 0, pending: true };
    run = current;
    eventFeed.textContent = "";
    guideCard.classList.add("hidden");
    setPhase("running", goal);
    pushLine(`[${mode}] ${goal}`);
    if (mode === "guide") showGuide(null);
    try {
      const before = await api("events").catch(() => []);
      if (current !== run) return;
      if (Array.isArray(before)) before.forEach((ev) => current.old.add(runIdOf(ev)));
      startPolling(current);
      const data = await api("run", { goal, mode, allow_reflex: true, allow_skill_cache: true });
      if (current !== run) return;
      await settle(current, data);
    } catch (err) {
      if (current !== run) return;
      if (!current.guided) guideCard.classList.add("hidden");
      setPhase("idle", err.message);
      pushLine(`Error: ${err.message}`);
    }
  }

  async function answerPrompt(path, fields, approved) {
    const current = run;
    if (!current || phase !== "waiting") return;
    promptButtons.forEach((button) => (button.disabled = true));
    current.pending = true;
    try {
      const data = await api(path, { run_id: current.waitingId, ...fields });
      if (current !== run) return;
      if (data.ok === false) throw new Error(data.error || "request refused");
      current.prompt = "";
      pushLine(`[safety] ${path === "respond" ? "reply sent" : approved ? "approved" : "rejected"}`);
      if (data.state) {
        setPhase("running", "Resuming");
        startPolling(current);
        await settle(current, data);
        return;
      }
      current.pending = false;
      if (approved) {
        setPhase("running", "Resuming");
        startPolling(current);
      } else {
        setPhase("idle", "Rejected");
      }
    } catch (err) {
      if (current !== run) return;
      current.pending = false;
      promptButtons.forEach((button) => (button.disabled = false));
      statusText.textContent = err.message;
    }
  }

  async function stopRun() {
    run = null;
    guideCard.classList.add("hidden");
    setPhase("idle", "Stopping...");
    try {
      await api("stop", {});
      if (!run) statusText.textContent = "Stopped";
    } catch (err) {
      statusText.textContent = `Stop failed: ${err.message}`;
    }
  }

  async function loadDoctor() {
    try {
      const report = await api("doctor");
      const engine = (report.engines || []).find((item) => item.available);
      const perms = report.permissions || {};
      const granted = [perms.accessibility, perms.screen_recording].filter(Boolean).length;
      healthLabel.textContent = engine ? engine.name : "Reflex Only";
      healthDot.className = `dot ${["bad", "warn", "ok"][granted]}`;
      healthPill.title = [
        `Accessibility: ${perms.accessibility ? "granted" : "missing"}`,
        `Screen recording: ${perms.screen_recording ? "granted" : "missing"}`,
        engine && engine.model,
        perms.note,
      ].filter(Boolean).join("\n");
    } catch (err) {
      healthLabel.textContent = "Offline";
      healthDot.className = "dot bad";
      healthPill.title = err.message;
    }
  }

  function enabledIn(data, source) {
    const key = source === "mic" ? "mic_enabled" : "loopback_enabled";
    if (typeof data[key] === "boolean") return data[key];
    if (data.source === source && typeof data.enabled === "boolean") return data.enabled;
    return undefined;
  }

  async function loadAudio() {
    try {
      const data = await api("audio");
      for (const button of audioButtons) {
        const source = button.dataset.source;
        const available = data[source === "mic" ? "mic_available" : "loopback_available"];
        button.disabled = available === false;
        button.title = available === false ? data.note || "Unavailable" : "";
        button.setAttribute("aria-pressed", String(enabledIn(data, source) === true));
      }
    } catch (err) {
      audioButtons.forEach((button) => (button.title = err.message));
    }
  }

  async function toggleAudio(button) {
    const source = button.dataset.source;
    const enabled = button.getAttribute("aria-pressed") !== "true";
    button.disabled = true;
    try {
      const data = await api("audio", { source, enabled });
      if (data.ok === false) throw new Error(data.error || "request refused");
      button.setAttribute("aria-pressed", String(enabledIn(data, source) ?? enabled));
      button.title = "";
    } catch (err) {
      button.title = err.message;
      statusText.textContent = `Audio: ${err.message}`;
    } finally {
      button.disabled = false;
    }
  }

  runBtn.addEventListener("click", runGoal);
  stopBtn.addEventListener("click", stopRun);
  goalInput.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && !ev.isComposing) runGoal();
    if (ev.key === "Escape") stopRun();
  });
  $("approve-btn").addEventListener("click", () => answerPrompt("approve", { approve: true }, true));
  $("reject-btn").addEventListener("click", () => answerPrompt("approve", { approve: false }, false));
  replyRow.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const answer = replyInput.value.trim();
    if (answer) answerPrompt("respond", { answer }, true);
  });
  $("guide-dismiss").addEventListener("click", dismissGuide);
  audioButtons.forEach((button) => button.addEventListener("click", () => toggleAudio(button)));
  healthPill.addEventListener("click", loadDoctor);
  window.addEventListener("focus", loadDoctor);

  loadDoctor();
  loadAudio();
})();
