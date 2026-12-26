(() => {
  const apiBase = window.STARFALL_API || "";
  const goalInput = document.getElementById("goal-input");
  const modeSelect = document.getElementById("mode-select");
  const runBtn = document.getElementById("run-btn");
  const stopBtn = document.getElementById("stop-btn");
  const starMark = document.getElementById("star-mark");
  const phasePill = document.getElementById("phase-pill");
  const statusText = document.getElementById("status-text");
  const eventFeed = document.getElementById("event-feed");

  function setBusy(busy, label) {
    runBtn.classList.toggle("hidden", busy);
    stopBtn.classList.toggle("hidden", !busy);
    starMark.classList.toggle("active", busy);
    phasePill.textContent = busy ? "Running" : "Idle";
    if (label) statusText.textContent = label;
  }

  function pushLine(text) {
    const li = document.createElement("li");
    li.textContent = text;
    eventFeed.prepend(li);
    while (eventFeed.children.length > 6) {
      eventFeed.removeChild(eventFeed.lastChild);
    }
  }

  async function runGoal() {
    const goal = goalInput.value.trim();
    if (!goal) return;
    setBusy(true, goal);
    pushLine(`[${modeSelect.value}] ${goal}`);
    try {
      const res = await fetch(`${apiBase}/v1/starfall/run`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          goal,
          mode: modeSelect.value,
          allow_reflex: true,
          allow_skill_cache: true,
        }),
      });
      const data = await res.json();
      setBusy(false, data.summary || data.state || "Done");
      pushLine(`Result: ${data.state || "ok"} (${data.steps_taken || 0} steps)`);
    } catch (err) {
      setBusy(false, String(err));
      pushLine(`Error: ${err}`);
    }
  }

  async function stopRun() {
    try {
      await fetch(`${apiBase}/v1/starfall/stop`, { method: "POST" });
    } finally {
      setBusy(false, "Stopped");
    }
  }

  runBtn.addEventListener("click", runGoal);
  stopBtn.addEventListener("click", stopRun);
  goalInput.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") runGoal();
    if (ev.key === "Escape") stopRun();
  });
})();
