import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const script = readFileSync(new URL("hud.js", import.meta.url), "utf8");
const html = readFileSync(new URL("index.html", import.meta.url), "utf8");
const flush = () => new Promise(resolve => setImmediate(resolve));
const element = { kind: "element", app_name: "Safari", title: "시작 페이지", bounds: { x: 5, y: 6, w: 70, h: 80 }, observed_at_ms: 123 };
const region = { kind: "region", bounds: { x: -44, y: 10, w: 420, h: 260 }, observed_at_ms: 456 };

function node() {
  return {
    children: [], classList: { add() {}, remove() {}, toggle() {} },
    addEventListener(type, fn) { this[type] = fn; },
    setAttribute(name, value) { this[name] = value; },
    focus() { this.focused = true; }, blur() { this.focused = false; },
    prepend(...children) { this.children.unshift(...children); },
    append(...children) { this.children.push(...children); },
    replaceChildren() { this.children = []; },
  };
}

async function hud({ chat = false, ask, observe, approve, routes = {}, secret, botFace } = {}) {
  const nodes = Object.fromEntries(Array.from(html.matchAll(/id="([\w-]+)"/g), ([, id]) => [id, node()]));
  const window = node();
  const document = { ...node(), getElementById: id => nodes[id], createElement: node };
  window.STARFALL_SECRET = secret;
  if (botFace) window.BotFace = botFace;
  const calls = [], messages = [], timers = new Map();
  const fetch = async (url, options) => {
    const path = url.split("/").pop();
    calls.push({ path, ...options });
    const data = await (path === "ask" ? ask?.() : path === "approve" ? approve?.() : path === "observe" ? (observe?.() ?? { nodes: [] }) : routes[path]?.() ?? {});
    return { ok: !data?.httpStatus, status: data?.httpStatus || 200, json: async () => data };
  };
  const postMessage = message => {
    messages.push(message);
    if (message.path === "/api/state") window.__starfallBridgeReply(message.id, chat, chat ? 200 : 503, "{}");
    if (message.op === "captureUpload") window.__starfallBridgeReply(message.id, true, 200, JSON.stringify({ id: `att-${message.id}` }));
  };
  window.webkit = { messageHandlers: { starfallHud: { postMessage } } };
  runInNewContext(script, {
    window, document, fetch, AbortController,
    setTimeout(fn, delay) { timers.set(fn, delay); return fn; },
    clearTimeout(fn) { timers.delete(fn); },
  });
  await flush();
  return {
    window, document, nodes, calls, messages,
    fire(delay) {
      for (const [fn, ms] of [...timers]) if (ms === delay) { timers.delete(fn); fn(); }
    },
    escape() { window.keydown({ key: "Escape", preventDefault() {} }); },
    keydown(timeStamp, options = {}) {
      let stopped = false;
      const event = { key: "Escape", timeStamp, preventDefault() {}, stopPropagation() { stopped = true; }, ...options };
      document.keydown(event);
      if (!stopped) window.keydown(event);
    },
    async submit(text = "compare") {
      nodes["pill-input"].value = text;
      nodes["pill-form"].submit({ preventDefault() {} });
      await flush();
    },
  };
}

test("both picker buttons, live preview, ordered removal and stepped focus restore", async () => {
  const h = await hud();
  h.nodes["btn-pick"].click();
  h.nodes["btn-region"].click();
  assert.deepEqual(h.messages.slice(-2).map(m => m.op), ["pickTarget", "pickRegion"]);
  const chips = h.nodes["ctx-chips"];
  h.window.__starfallTargets([element], true);
  assert.equal(chips.children[0].title, "Safari · 시작 페이지");
  h.window.__starfallTargets([element, region, element], false);
  chips.children[0].click();
  assert.equal(h.messages.at(-1).index, 0);
  h.escape();
  assert.equal(h.messages.at(-1).index, 1);
  assert.deepEqual(chips.children.map(c => c.title), ["선택한 영역 420×260"]);
  assert.equal(h.nodes["whisper-text"].textContent, "최근 선택을 뺐어요");
  h.escape();
  assert.equal(chips.children.length, 0);
  h.escape();
  assert.equal(h.messages.at(-1).op, "restoreFocus");
});

test("running follow retains targets on first Escape and disables intervention on stop", async () => {
  const h = await hud({ ask: () => ({ state: "running", run_id: "r" }) });
  h.window.__starfallTargets([element, region], false);
  await h.submit();
  assert.deepEqual(JSON.parse(h.calls.at(-1).body).targets, [element, region]);
  assert.equal(h.messages.at(-1).running, true);
  h.escape();
  assert.equal(h.calls.at(-1).path, "stop");
  assert.equal(h.messages.at(-1).running, false);
  assert.equal(h.nodes["ctx-chips"].children.length, 2);
  h.window.__starfallUserIntervened();
  assert.equal(h.calls.filter(c => c.path === "stop").length, 1);
});

test("slow ask cancellation aborts fetch and ignores a late answer", async () => {
  let finish;
  const h = await hud({ ask: () => new Promise(resolve => { finish = resolve; }) });
  await h.submit();
  const pending = h.calls.at(-1);
  h.fire(15000);
  assert.doesNotMatch(h.nodes["whisper-text"].textContent, /권한 확인/);
  assert.match(h.nodes["whisper-text"].textContent, /응답을 기다리고/);
  assert.equal(h.nodes["wait-cancel"].hidden, false);
  h.nodes["wait-cancel"].click();
  assert.ok(pending.signal.aborted);
  finish({ answer: "late" });
  await flush();
  assert.equal(h.nodes["whisper-text"].textContent, "");
  assert.deepEqual(JSON.parse(h.calls.find(c => c.path === "overlay").body), { type: "clear_annotations" });
  assert.equal(h.calls.at(-1).path, "stop");
});

test("intervention ignores non-driving wait and pauses once during active driving", async () => {
  const h = await hud({ ask: () => ({ state: "running", run_id: "r1" }) });
  await h.submit();
  h.window.__starfallUserIntervened();
  h.window.__starfallUserIntervened();
  await flush();
  assert.match(h.nodes["whisper-text"].textContent, /사용자 입력/);
  assert.equal(h.nodes["pause-resume"].hidden, false);
  h.nodes["pause-resume"].click();
  await flush();
  assert.deepEqual(h.calls.slice(-4).map(c => c.path), ["ask", "stop", "observe", "ask"]);
  assert.equal(JSON.parse(h.calls.at(-1).body).text, "compare");
});

test("intervention does not pause while waiting for LLM/chat reply", async () => {
  let finish;
  const h = await hud({ ask: () => new Promise(resolve => { finish = resolve; }) });
  await h.submit();
  assert.ok(!h.messages.some(m => m.op === "setRunning" && m.running === true));
  h.window.__starfallUserIntervened();
  await flush();
  assert.equal(h.calls.filter(c => c.path === "stop").length, 0);
  finish({ answer: "still ok" });
  await flush();
  assert.equal(h.nodes["whisper-text"].textContent, "still ok");
});

test("failed recheck prevents resubmission", async () => {
  const h = await hud({ ask: () => ({ state: "running", run_id: "r2" }), observe: () => ({ ok: false }) });
  await h.submit();
  h.window.__starfallUserIntervened();
  await flush();
  h.nodes["pause-resume"].click();
  await flush();
  assert.equal(h.calls.at(-1).path, "observe");
  assert.equal(h.messages.at(-1).busy, false);
});

test("Constellation sends clean text with cropped PNG attachments and structured starfallAnswer", async () => {
  const h = await hud({ chat: true });
  h.window.__starfallTargets([element, region], false);
  await h.submit();
  await flush();
  const chat = h.messages.at(-1);
  assert.equal(chat.path, "/api/chat");
  const body = JSON.parse(chat.body);
  assert.equal(body.computerId, "local");
  assert.equal(body.text, "compare");
  assert.equal(body.attachments.length, 2);
  const sf = JSON.parse(body.starfallAnswer);
  assert.equal(sf.context.app_name, "Safari");
  assert.equal(sf.context.title, element.title);
  assert.ok(sf.answer.includes("420x260"));
  h.fire(15000);
  assert.equal(h.nodes["run-actions"].hidden, false);
  h.nodes["wait-cancel"].click();
  h.window.__starfallBridgeReply(chat.id, true, 200, "{}");
  await flush();
  assert.ok(h.messages.some(m => m.op === "cancelBridge" && m.id === chat.id));
  assert.ok(!h.calls.some(c => c.path === "ask"));
});

test("resume refuses to act on a replaced element at the old coordinates", async () => {
  const h = await hud({
    ask: () => ({ state: "running", run_id: "r3" }),
    observe: () => ({ app_name: "Safari", nodes: [{ bounds: element.bounds, title: "changed" }] }),
  });
  h.window.__starfallTargets([element], false);
  await h.submit();
  h.window.__starfallUserIntervened();
  await flush();
  h.nodes["pause-resume"].click();
  await flush();
  assert.equal(h.calls.at(-1).path, "observe");
  assert.equal(h.nodes["pill-input"].value, "compare");
  assert.match(h.nodes["whisper-text"].textContent, /다시 선택/);
});

test("late answers and duplicate takeover IDs cannot interrupt a resumed generation", async () => {
  const replies = [];
  let count = 0;
  const h = await hud({ ask: () => (++count === 1 ? { state: "running", run_id: "r4" } : new Promise(resolve => replies.push(resolve))) });
  await h.submit();
  h.window.__starfallUserIntervened(12);
  await flush();
  h.nodes["pause-resume"].click();
  await flush();
  h.window.__starfallUserIntervened(12);
  h.window.__starfallUserIntervened(9);
  assert.equal(h.nodes["ask-actions"].hidden, true);
  assert.equal(h.calls.filter(c => c.path === "stop").length, 1);
  replies[0]({ answer: "fresh" });
  await flush();
  assert.equal(h.nodes["whisper-text"].textContent, "fresh");
});

test("permission refusals show alternatives without retry and generic 403 avoids macOS permission advice", async () => {
  for (const [missing_permission, fallback] of [["accessibility", "manual"], ["screen_recording", "read_only"], ["automation", "read_only"]]) {
    const h = await hud({ ask: () => ({ httpStatus: 403, missing_permission, reason: "denied", fallback }) });
    await h.submit();
    h.fire(15000);
    const text = h.nodes["whisper-text"].textContent;
    assert.match(text, /권한이 필요/);
    assert.doesNotMatch(text, /[a-zA-Z{}]/);
    assert.ok(text.includes(fallback === "manual" ? "직접" : "읽기 전용"));
    assert.deepEqual(h.calls.filter(c => ["ask", "run"].includes(c.path)).map(c => c.path), ["ask"]);
    assert.equal(h.messages.at(-1).busy, false);
  }
  const authDenied = await hud({ ask: () => ({ httpStatus: 403, code: "auth_required", error: "denied" }) });
  await authDenied.submit();
  assert.doesNotMatch(authDenied.nodes["whisper-text"].textContent, /시스템 설정/);
});

test("stale approval and uncertain submit are terminal", async () => {
  for (const result of [{ httpStatus: 409, state: "failed", summary: "stale" }, { receipts: [{ outcome: "uncertain", reason: "uncertain" }] }]) {
    const h = await hud({ ask: () => ({ state: "waiting_confirmation", run_id: "r" }), approve: () => result });
    await h.submit();
    h.nodes["confirm-yes"].click();
    await flush();
    h.nodes["confirm-yes"].click();
    await flush();
    assert.match(h.nodes["whisper-text"].textContent, /만료|확실하지/);
    assert.equal(h.calls.filter(c => c.path === "approve").length, 1);
    assert.equal(h.nodes["ask-actions"].hidden, true);
  }
});

test("open and picker commit focus immediately; Enter sends once outside IME composition", async () => {
  let finish;
  const h = await hud({ ask: () => new Promise(resolve => { finish = resolve; }) });
  const input = h.nodes["pill-input"];
  const badge = h.nodes.whisper.children[0];
  assert.equal(input.focused, true);
  h.escape();
  assert.equal(input.focused, false);
  h.window.__starfallFocus();
  assert.equal(input.focused, true);
  input.blur();
  h.window.__starfallTargets([region], false);
  assert.equal(input.focused, true);
  input.value = "보내기";
  const enter = { key: "Enter", preventDefault() {} };
  input.keydown({ ...enter, isComposing: true });
  input.keydown({ ...enter, keyCode: 229 });
  input.keydown({ ...enter, repeat: true });
  assert.equal(h.calls.some(c => c.path === "ask"), false);
  input.keydown(enter);
  assert.equal(h.calls.at(-1).path, "ask");
  assert.equal(badge.hidden, false);
  assert.equal(badge.textContent, "확인 중");
  h.fire(15000);
  assert.equal(badge.textContent, "응답 대기 중");
  finish({ answer: "완료" });
  await flush();
  assert.equal(badge.hidden, true);
  assert.equal(h.calls.filter(c => c.path === "ask").length, 1);
});

test("failed responses hide backend diagnostics and clear progress", async () => {
  const raw = '{"error":"connection refused"}';
  for (const result of [{ httpStatus: 500, error: raw }, { state: "failed", summary: raw, answer: raw }, { ok: false, reason: raw }]) {
    const h = await hud({ ask: () => result });
    await h.submit();
    const text = h.nodes["whisper-text"].textContent;
    assert.match(text, /처리하지 못했어요/);
    assert.doesNotMatch(text, /[a-zA-Z{}]/);
    assert.equal(h.nodes.whisper.children[0].hidden, true);
  }
});

const drive = driving => ({ event: "drive_state_changed", driving });
const runEvent = (run_id, state, summary) => ({ event: "run_finished", status: { run_id, state, summary } });
const deferred = () => {
  let resolve;
  const promise = new Promise(done => { resolve = done; });
  return { promise, resolve };
};
const running = h => h.messages.filter(m => m.op === "setRunning").map(m => m.running);
const count = (h, path) => h.calls.filter(c => c.path === path).length;
const whisper = h => h.nodes["whisper-text"].textContent;
async function tick(h, delay) {
  h.fire(delay);
  await flush();
}

test("synchronous ask takes over only while new drive events report driving", async () => {
  const reply = deferred();
  let events = [drive(true)];
  const h = await hud({ ask: () => reply.promise, routes: { events: () => events } });
  await h.submit();
  await tick(h, 250);
  assert.deepEqual(running(h), []);
  h.window.__starfallUserIntervened(1);
  assert.equal(count(h, "stop"), 0);
  events = [...events, drive(false), drive(true)];
  await tick(h, 250);
  assert.deepEqual(running(h), [true]);
  events = [...events, drive(false)];
  await tick(h, 250);
  assert.deepEqual(running(h), [true, false]);
  events = [...events, drive(true)];
  await tick(h, 250);
  h.window.__starfallUserIntervened(2);
  assert.equal(count(h, "stop"), 1);
  assert.deepEqual(running(h), [true, false, true, false]);
  assert.match(whisper(h), /사용자 입력/);
});

test("drive events are detected after the event history window is full", async () => {
  const reply = deferred();
  let events = Array.from({ length: 200 }, (_, step_index) => ({ event: "step_planned", step_index }));
  const h = await hud({ ask: () => reply.promise, routes: { events: () => events } });
  await h.submit();
  events = [...events.slice(1), drive(true)];
  await tick(h, 250);
  assert.deepEqual(running(h), [true]);
});

test("run fallback is watched and a late event poll cannot revive a finished request", async () => {
  const reply = deferred(), late = deferred();
  let events = [];
  const h = await hud({ ask: () => ({ httpStatus: 404 }), routes: { run: () => reply.promise, events: () => events } });
  await h.submit();
  events = [drive(true)];
  await tick(h, 250);
  assert.deepEqual(running(h), [true]);
  events = late.promise;
  await tick(h, 250);
  reply.resolve({ answer: "끝" });
  await flush();
  late.resolve([drive(true), drive(false), drive(true)]);
  await flush();
  assert.deepEqual(running(h), [true, false]);
  events = [];
  await tick(h, 250);
  const polls = count(h, "events");
  await tick(h, 250);
  assert.equal(count(h, "events"), polls);
});

test("a request that errors or is stopped ends the event watcher", async () => {
  for (const finish of [(h, reply) => reply.resolve({ httpStatus: 500 }), h => h.escape()]) {
    const reply = deferred();
    const h = await hud({ ask: () => reply.promise, routes: { events: () => [] } });
    await h.submit();
    finish(h, reply);
    await flush();
    await tick(h, 250);
    const polls = count(h, "events");
    await tick(h, 250);
    assert.equal(count(h, "events"), polls);
  }
});

test("respond presents its direct status without following stale history", async () => {
  const h = await hud({
    ask: () => ({ state: "waiting_human_input", run_id: "q", summary: "어느 파일?" }),
    routes: {
      events: () => [runEvent("q", "waiting_human_input", "어느 파일?")],
      respond: () => ({ ok: true, run_id: "q", status: { run_id: "q", state: "completed", summary: "파일을 열었어요." } }),
    },
  });
  await h.submit();
  await h.submit("notes.txt");
  assert.deepEqual(JSON.parse(h.calls.find(c => c.path === "respond").body), { run_id: "q", answer: "notes.txt" });
  assert.equal(whisper(h), "파일을 열었어요.");
  assert.equal(h.messages.at(-1).running ?? h.messages.at(-1).busy, false);
  const polls = count(h, "events");
  await tick(h, 600);
  assert.equal(count(h, "events"), polls);
});

test("follow after respond skips the stale finish and presents the latest one", async () => {
  for (const status of [undefined, { run_id: "q", state: "running" }]) {
    const stale = runEvent("q", "waiting_human_input", "이전 질문");
    let events = [stale];
    const h = await hud({
      ask: () => ({ state: "waiting_human_input", run_id: "q", summary: "이전 질문" }),
      routes: { events: () => events, respond: () => ({ ok: true, run_id: "q", status }) },
    });
    await h.submit();
    await h.submit("답");
    await tick(h, 600);
    assert.notEqual(whisper(h), "이전 질문");
    events = [stale, runEvent("other", "completed", "다른 작업"), runEvent("q", "completed", "중간"), runEvent("q", "completed", "최종")];
    await tick(h, 600);
    assert.equal(whisper(h), "최종");
  }
});

test("control secret is attached to POST requests only when configured", async () => {
  for (const [secret, expected] of [["local-key", "local-key"], ["", undefined], [undefined, undefined], [42, undefined]]) {
    const h = await hud({ secret, ask: () => ({ state: "waiting_confirmation", run_id: "r" }) });
    await h.submit();
    h.nodes["confirm-yes"].click();
    await flush();
    for (const path of ["ask", "approve"]) {
      assert.equal(h.calls.find(c => c.path === path).headers["X-Starfall-Secret"], expected);
    }
    assert.ok(h.calls.filter(c => c.method !== "POST").every(c => !c.headers));
  }
});

test("failure summaries are shown only when they are short plain Korean", async () => {
  const safe = "저장 버튼을 찾지 못했어요. 화면을 확인해 주세요.";
  for (const state of ["failed", "error"]) {
    const h = await hud({ ask: () => ({ state, summary: ` ${safe} ` }) });
    await h.submit();
    assert.equal(whisper(h), safe);
    await tick(h, 6000);
    assert.equal(whisper(h), "");
  }
  for (const summary of ["planner failed", "오류: timeout", "오류 {1}", "오류 [1]", "오류 `1`", "12345", "가".repeat(201), "", undefined, 7]) {
    const h = await hud({ ask: () => ({ state: "failed", summary }) });
    await h.submit();
    assert.match(whisper(h), /처리하지 못했어요/);
  }
});

test("every Antigravity spelling collects peer sessions for a transfer", async () => {
  for (const [name, expected] of [["안티그래비티", 1], ["안티그라비티", 1], ["Antigravity", 1], ["다른 앱", 0]]) {
    const h = await hud({ chat: true, routes: { peers: () => [{ session_id: "session-1", title: "작업" }] } });
    await h.submit(`${name} 세션 옮겨줘`);
    assert.equal(count(h, "peers"), expected);
    const body = JSON.parse(h.messages.findLast(m => m.path === "/api/chat").body);
    assert.equal(Boolean(body.starfallAnswer), expected === 1);
  }
});

test("cursor context polling backs off on missing permission and recovers once granted", async () => {
  let context = { httpStatus: 403, missing_permission: "accessibility", fallback: "manual" };
  const h = await hud({ routes: { "cursor-context": () => context } });
  assert.equal(count(h, "cursor-context"), 1);
  await tick(h, 600);
  assert.equal(count(h, "cursor-context"), 1);
  context = element;
  await tick(h, 5000);
  assert.equal(count(h, "cursor-context"), 2);
  assert.equal(h.nodes["ctx-chips"].children[0].title, "Safari · 시작 페이지");
  await tick(h, 600);
  assert.equal(count(h, "cursor-context"), 3);
});

test("resume without element targets still requires the original app and window", async () => {
  const cursor = { ...element, window_id: 7 };
  const placed = { ...region, app_name: "Safari", window_id: 7, window_title: "시작" };
  const cases = [
    [cursor, [], { app_name: "Finder", window_id: 7 }, false],
    [cursor, [], { app_name: "Safari", window_id: 8 }, false],
    [cursor, [], { app_name: "Safari", window_id: 0 }, true],
    [cursor, [], { app_name: "Safari", window_id: 7 }, true],
    [undefined, [], { app_name: "Finder" }, true],
    [undefined, [placed], { app_name: "Finder", window_id: 7, window_title: "시작" }, false],
    [undefined, [placed], { app_name: "Safari", window_id: 8, window_title: "시작" }, false],
    [undefined, [placed], { app_name: "Safari", window_id: 7, window_title: "다른 창" }, false],
    [undefined, [placed], { app_name: "Safari", window_id: 7, window_title: "시작" }, true],
    [undefined, [region], { app_name: "Finder" }, true],
  ];
  for (const [context, targets, snapshot, allowed] of cases) {
    const h = await hud({
      ask: () => ({ state: "running", run_id: "r" }),
      observe: () => ({ ...snapshot, nodes: [] }),
      routes: { "cursor-context": () => context },
    });
    if (targets.length) h.window.__starfallTargets(targets, false);
    await h.submit();
    h.window.__starfallUserIntervened();
    await flush();
    h.nodes["pause-resume"].click();
    await flush();
    assert.equal(count(h, "ask"), allowed ? 2 : 1, JSON.stringify([targets, snapshot]));
    if (!allowed) assert.match(whisper(h), /다시 선택/);
  }
});

test("only the active picker button is pressed during preview", async () => {
  const h = await hud();
  const pressed = () => ["btn-pick", "btn-region"].map(id => h.nodes[id]["aria-pressed"]);
  for (const [button, expected] of [["btn-region", ["false", "true"]], ["btn-pick", ["true", "false"]], [null, ["true", "false"]]]) {
    if (button) h.nodes[button].click();
    h.window.__starfallTargets([], true);
    assert.deepEqual(pressed(), expected);
    h.window.__starfallTargets([], false);
    assert.deepEqual(pressed(), ["false", "false"]);
  }
  h.nodes["btn-region"].click();
  h.window.__starfallTargets([], true);
  h.window.__starfallTargets([], false);
  h.window.__starfallTargets([], true);
  assert.deepEqual(pressed(), ["true", "false"]);
});

test("an earlier stop cannot settle a newer stop still in flight", async () => {
  for (const first of [{}, { httpStatus: 500 }]) {
    const stops = [];
    const h = await hud({
      ask: () => ({ state: "running", run_id: "r" }),
      routes: {
        audio: () => ({ mic_enabled: true }),
        stop: () => { const next = deferred(); stops.push(next); return next.promise; },
      },
    });
    await h.submit();
    h.escape();
    h.nodes["btn-mic"].click();
    await flush();
    h.escape();
    assert.equal(stops.length, 2);
    stops[0].resolve(first);
    await flush();
    assert.equal(whisper(h), "");
    await h.submit();
    assert.equal(count(h, "ask"), 1);
    stops[1].resolve({});
    await flush();
    await h.submit();
    assert.equal(count(h, "ask"), 2);
  }
});

test("selected target context stays within 7500 UTF-8 bytes", async () => {
  const long = { ...element, app_name: "앱".repeat(3000), window_title: "\u0001".repeat(3000), title: "😀".repeat(3000), role: "역할".repeat(3000) };
  const many = Array.from({ length: 60 }, (_, i) => ({ ...element, title: `${i} ${"제목".repeat(40)}` }));
  for (const targets of [[long], many]) {
    const h = await hud({ chat: true });
    h.window.__starfallTargets(targets, false);
    await h.submit();
    const body = JSON.parse(h.messages.findLast(m => m.path === "/api/chat").body);
    assert.ok(Buffer.byteLength(body.starfallAnswer) <= 7500);
    const { answer, context } = JSON.parse(body.starfallAnswer);
    assert.equal(answer, context.value);
    assert.match(answer, /^1\. /);
    if (targets === many) assert.match(answer, /\+\d+ more$/);
    assert.equal(body.attachments.length, targets.length);
  }
});

test("driving resumed by a synchronous respond can be taken over", async () => {
  const reply = deferred();
  let events = [];
  const h = await hud({
    ask: () => ({ state: "waiting_human_input", run_id: "q", summary: "어느 파일?" }),
    routes: { events: () => events, respond: () => reply.promise },
  });
  await h.submit();
  await h.submit("notes.txt");
  events = [drive(true)];
  await tick(h, 250);
  assert.equal(running(h).at(-1), true);
  h.window.__starfallUserIntervened();
  assert.equal(count(h, "stop"), 1);
});

function postBody(h, path) {
  const call = h.calls.findLast(c => c.path === path);
  assert.equal(call.method, "POST");
  assert.equal(call.headers["X-Starfall-Secret"], "local-key");
  return JSON.parse(call.body);
}

test("busy form steers without replacing the run or losing its eventual answer", async () => {
  let events = [];
  const h = await hud({
    secret: "local-key", ask: () => ({ state: "running", run_id: "r" }),
    routes: { events: () => events },
  });
  const input = h.nodes["pill-input"];
  await h.submit();
  const ask = h.calls.at(-1);
  assert.match(input.placeholder, /방향 수정.*Esc×2/);
  await h.submit("   ");
  assert.equal(count(h, "steer"), 0);
  await h.submit("  왼쪽으로  ");
  assert.deepEqual(postBody(h, "steer"), { text: "왼쪽으로" });
  assert.equal(input.value, "");
  assert.equal(whisper(h), "방향 수정 전달됨: 왼쪽으로");
  assert.equal(h.messages.findLast(m => m.op === "setBusy").busy, true);
  assert.equal(ask.signal.aborted, false);
  assert.equal(count(h, "ask"), 1);
  assert.equal(count(h, "stop"), 0);
  events = [runEvent("r", "completed", "완료")];
  await tick(h, 600);
  assert.equal(whisper(h), "완료");
  assert.equal(input.placeholder, "별채에게 메시지 보내기");
});

test("pending confirmation keeps priority over steering", async () => {
  const approval = deferred();
  const h = await hud({ ask: () => ({ state: "waiting_confirmation", run_id: "r" }), approve: () => approval.promise });
  await h.submit();
  h.nodes["confirm-yes"].click();
  await h.submit("보류");
  assert.equal(count(h, "steer"), 0);
  assert.equal(h.nodes["pill-input"].value, "보류");
  approval.resolve({ answer: "완료" });
  await flush();
});

test("speed cycles immediately and saves each setting with the control secret", async () => {
  const h = await hud({ secret: "local-key", routes: { settings: () => ({ httpStatus: 404 }) } });
  const button = h.nodes["btn-speed"];
  assert.equal(count(h, "settings"), 1);
  assert.equal(button["data-speed"], "normal");
  for (const [speed, label, badge] of [["fast", "빠르게", "2×"], ["instant", "즉시", "⚡"], ["slow", "느리게", "0.5×"], ["normal", "보통", "1×"]]) {
    button.click();
    assert.equal(button["data-speed"], speed);
    assert.equal(button.textContent, badge);
    assert.equal(button.title, `커서 속도: ${label}`);
    assert.equal(button["aria-label"], button.title);
    assert.deepEqual(postBody(h, "settings"), { cursor_speed: speed });
  }
  assert.equal(count(h, "settings"), 5);
});

test("saved speed loads unless the user already cycled it", async () => {
  const saved = await hud({ routes: { settings: () => ({ cursor_speed: "slow" }) } });
  assert.equal(saved.nodes["btn-speed"].textContent, "0.5×");
  const reply = deferred();
  const h = await hud({ routes: { settings: () => reply.promise } });
  h.nodes["btn-speed"].click();
  reply.resolve({ cursor_speed: "instant" });
  await flush();
  assert.equal(h.nodes["btn-speed"]["data-speed"], "fast");
});

test("native double Escape aborts a pending run and clears annotations despite a late answer", async () => {
  const reply = deferred();
  const h = await hud({ secret: "local-key", ask: () => reply.promise });
  await h.submit();
  const ask = h.calls.at(-1);
  h.window.__starfallDoubleEsc();
  assert.ok(ask.signal.aborted);
  assert.deepEqual(postBody(h, "stop"), {});
  assert.deepEqual(postBody(h, "overlay"), { type: "clear_annotations" });
  assert.equal(h.messages.at(-1).busy, false);
  reply.resolve({ answer: "늦은 응답" });
  await flush();
  assert.equal(whisper(h), "긴급 정지 (Esc×2)");
});

test("document double Escape includes 400 ms and excludes repeats, composition and slow pairs", async () => {
  const h = await hud({ secret: "local-key" });
  h.keydown(0);
  h.keydown(100, { repeat: true });
  h.keydown(200, { isComposing: true });
  h.keydown(401);
  assert.equal(count(h, "stop"), 0);
  h.keydown(801);
  assert.equal(count(h, "stop"), 1);
  assert.deepEqual(postBody(h, "stop"), {});
  assert.deepEqual(postBody(h, "overlay"), { type: "clear_annotations" });
  assert.equal(whisper(h), "긴급 정지 (Esc×2)");
});

test("native and document notifications for the same double Escape stop once in either order", async () => {
  for (const nativeFirst of [true, false]) {
    const h = await hud({ ask: () => ({ state: "running", run_id: "r" }) });
    await h.submit();
    h.keydown(100);
    assert.equal(running(h).at(-1), false);
    if (nativeFirst) h.window.__starfallDoubleEsc(7);
    h.keydown(300);
    if (!nativeFirst) h.window.__starfallDoubleEsc(7);
    await flush();
    assert.equal(count(h, "stop"), 1);
    assert.equal(count(h, "overlay"), 1);
    assert.equal(whisper(h), "긴급 정지 (Esc×2)");
    await h.submit();
    h.window.__starfallDoubleEsc(7);
    assert.equal(running(h).at(-1), true);
    h.window.__starfallDoubleEsc(8);
    assert.equal(running(h).at(-1), false);
  }
});

test("active mic steers a busy run once per new transcript segment and stops polling on cancel", async () => {
  const reply = deferred();
  let transcript = [{ ended_at_ms: 1, text: "이전 기록" }];
  const h = await hud({ secret: "local-key", ask: () => reply.promise, routes: { audio: () => ({ transcript }) } });
  await h.submit();
  h.nodes["btn-mic"].click();
  await flush();
  assert.deepEqual(postBody(h, "audio"), { source: "mic", enabled: true });
  await tick(h, 15000);
  transcript = [...transcript, { ended_at_ms: 2, text: " " }, { ended_at_ms: 3, source: "mic", text: "여기서 오른쪽" }];
  await tick(h, 1200);
  assert.equal(h.calls.filter(c => c.path === "audio" && !c.body).length, 2);
  assert.deepEqual(postBody(h, "steer"), { text: "여기서 오른쪽", source: "mic" });
  assert.equal(whisper(h), "음성 방향 수정: 여기서 오른쪽");
  assert.equal(h.nodes["run-actions"].hidden, false);
  await tick(h, 1200);
  assert.equal(count(h, "steer"), 1);
  h.nodes["wait-cancel"].click();
  assert.deepEqual(postBody(h, "audio"), { source: "mic", enabled: false });
  assert.deepEqual(postBody(h, "overlay"), { type: "clear_annotations" });
  const calls = count(h, "audio");
  await tick(h, 1200);
  assert.equal(count(h, "audio"), calls);
});

test("idle mic dictates while conversation mode automatically submits new speech", async () => {
  const transcript = [];
  const h = await hud({ ask: () => ({ answer: "완료" }), routes: { audio: () => ({ transcript }) } });
  h.nodes["btn-mic"].click();
  await flush();
  transcript.push({ ended_at_ms: 1, text: "입력" });
  await tick(h, 1200);
  assert.equal(h.nodes["pill-input"].value, "입력");
  assert.equal(count(h, "ask"), 0);
  h.nodes["btn-wave"].click();
  await flush();
  assert.equal(h.nodes["btn-wave"]["aria-pressed"], "true");
  transcript.push({ ended_at_ms: 2, text: "보내기" });
  await tick(h, 1200);
  assert.equal(JSON.parse(h.calls.find(c => c.path === "ask").body).text, "보내기");
  assert.equal(h.nodes["pill-input"].value, "");
  await tick(h, 1200);
  assert.equal(count(h, "ask"), 1);
});

test("turning off voice or unloading aborts a late audio poll before it can submit", async () => {
  for (const end of [h => h.nodes["btn-wave"].click(), h => h.window.unload()]) {
    const reply = deferred();
    let audio = {};
    const h = await hud({ routes: { audio: () => audio } });
    h.nodes["btn-wave"].click();
    await flush();
    audio = reply.promise;
    await tick(h, 1200);
    const poll = h.calls.at(-1);
    audio = {};
    end(h);
    assert.ok(poll.signal.aborted);
    reply.resolve({ transcript: [{ ended_at_ms: 1, text: "늦은 음성" }] });
    await flush();
    const calls = count(h, "audio");
    await tick(h, 1200);
    assert.equal(count(h, "audio"), calls);
    assert.equal(count(h, "ask"), 0);
  }
});

test("deadzone setting syncs to native bridge and undo button reverses last action", async () => {
  let undoState = { can_undo: true, label: "스크롤", remaining: 1 };
  const h = await hud({
    ask: () => ({ state: "completed", summary: "완료" }),
    routes: {
      settings: () => ({ cursor_speed: "normal", takeover_deadzone_pt: 72 }),
      undo: () => undoState,
    },
  });
  const dzMsg = h.messages.find(m => m.op === "setTakeoverDeadzone");
  assert.equal(dzMsg?.pt, 72);
  await h.submit("scroll down");
  h.fire(250);
  await flush();
  assert.equal(h.nodes["btn-undo"].hidden, false);
  assert.match(h.nodes["btn-undo"].title, /스크롤/);
  undoState = { ok: true, undone: true, summary: "스크롤 되돌렸어요.", can_undo: false, remaining: 0 };
  h.nodes["btn-undo"].click();
  await flush();
  assert.equal(h.nodes["whisper-text"].textContent, "스크롤 되돌렸어요.");
  assert.equal(h.nodes["btn-undo"].hidden, true);
});

test("visibility and focus pause cursor context polling and forward visibility to BotFace", async () => {
  const vis = [];
  const botFace = {
    mount: () => ({ update() {} }),
    stateForPhase: (p) => p,
    setVisible: (v) => vis.push(v),
  };
  const h = await hud({ botFace, routes: { "cursor-context": () => element } });
  assert.equal(count(h, "cursor-context"), 1);
  h.window.__starfallVisible(false);
  assert.deepEqual(vis, [false]);
  await tick(h, 600);
  assert.equal(count(h, "cursor-context"), 1);
  h.window.__starfallVisible(true);
  await flush();
  assert.deepEqual(vis, [false, true]);
  assert.equal(count(h, "cursor-context"), 2);
  h.window.blur();
  await tick(h, 600);
  assert.equal(count(h, "cursor-context"), 2);
  h.window.mousemove();
  await flush();
  assert.equal(count(h, "cursor-context"), 3);
  h.document.hidden = true;
  h.document.visibilitychange();
  await tick(h, 600);
  assert.equal(count(h, "cursor-context"), 3);
  h.document.hidden = false;
  h.document.visibilitychange();
  await flush();
  assert.equal(count(h, "cursor-context"), 4);
});

test("monotonic seq events detect drive transitions cleanly across sliding windows", async () => {
  const reply = deferred();
  let events = [{ seq: 10, event: "drive_state_changed", driving: true }];
  const h = await hud({ ask: () => reply.promise, routes: { events: () => events } });
  await h.submit();
  await tick(h, 250);
  assert.deepEqual(running(h), []);
  events = [{ seq: 11, event: "drive_state_changed", driving: true }];
  await tick(h, 250);
  assert.deepEqual(running(h), [true]);
  events = [{ seq: 11, event: "drive_state_changed", driving: true }, { seq: 12, event: "drive_state_changed", driving: false }];
  await tick(h, 250);
  assert.deepEqual(running(h), [true, false]);
  reply.resolve({ answer: "끝" });
  await flush();
});

test("hud maps phase names through BotFace.stateForPhase", async () => {
  const updates = [];
  const map = { idle: "own", thinking: "own", working: "pencil", waiting: "ask", listening: "ask" };
  const botFace = {
    stateForPhase: (p) => map[p] ?? "own",
    mount: (_host, opts) => {
      updates.push(opts.state);
      return { update(next) { if (next.state) updates.push(next.state); } };
    },
  };
  const h = await hud({
    botFace,
    ask: () => ({ state: "running", run_id: "r" }),
    routes: { audio: () => ({ mic_enabled: true }) },
  });
  await h.submit();
  h.escape();
  h.nodes["btn-mic"].click();
  await flush();
  assert.equal(updates[0], "own");
  assert.ok(updates.includes("pencil"));
  assert.ok(updates.includes("ask"));
});

test("botface dynamically sizes canvas via ResizeObserver, pauses RAF when hidden, and avoids subtree MutationObserver", () => {
  const botfaceSource = readFileSync(new URL("botface.js", import.meta.url), "utf8");
  const observedMutations = [];
  const resizeCallbacks = [];
  const canvases = [];
  let rafId = 0;
  const activeRafs = new Map();
  const makeGl = () => ({
    VERTEX_SHADER: 1,
    FRAGMENT_SHADER: 2,
    COMPILE_STATUS: 3,
    LINK_STATUS: 4,
    MAX_RENDERBUFFER_SIZE: 5,
    createShader: () => ({}),
    shaderSource() {},
    compileShader() {},
    getShaderParameter: () => true,
    createProgram: () => ({}),
    attachShader() {},
    bindAttribLocation() {},
    linkProgram() {},
    getProgramParameter: () => true,
    getUniformLocation: () => ({}),
    getParameter: () => 2048,
    getExtension: () => ({ loseContext() {} }),
  });
  const makeEl = (tag, parent = null) => ({
    tagName: tag,
    parentElement: parent,
    isConnected: true,
    style: {},
    children: [],
    width: 0,
    height: 0,
    classList: { add() {}, remove() {} },
    setAttribute() {},
    addEventListener() {},
    prepend() {},
    append(...xs) { this.children.push(...xs); },
    replaceChildren(...xs) { this.children = xs; },
    closest: () => null,
    getBoundingClientRect: () => ({ width: 36, height: 36 }),
    getContext(kind) {
      if (kind === "2d") return { canvas: this, clearRect() {}, drawImage() {} };
      if (kind === "webgl2") return makeGl();
      return null;
    },
  });
  const docEl = makeEl("HTML", null);
  const body = makeEl("BODY", docEl);
  const tray = makeEl("MAIN", body);
  const host = makeEl("DIV", tray);
  const matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
  const windowObj = {
    devicePixelRatio: 2,
    matchMedia,
    addEventListener() {},
    removeEventListener() {},
  };
  const documentObj = {
    hidden: false,
    documentElement: docEl,
    head: makeEl("HEAD", docEl),
    createElement(tag) {
      const el = makeEl(tag);
      if (tag === "canvas") canvases.push(el);
      return el;
    },
    createElementNS: (_ns, tag) => makeEl(tag),
    querySelectorAll: () => [],
    addEventListener() {},
    removeEventListener() {},
  };
  class FakeMutationObserver {
    observe(target, opts) { observedMutations.push({ target, opts }); }
    disconnect() {}
  }
  class FakeIntersectionObserver {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  class FakeResizeObserver {
    constructor(cb) { resizeCallbacks.push(cb); }
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  runInNewContext(botfaceSource, {
    window: windowObj,
    document: documentObj,
    matchMedia,
    devicePixelRatio: 2,
    performance: { now: () => 0 },
    MutationObserver: FakeMutationObserver,
    IntersectionObserver: FakeIntersectionObserver,
    ResizeObserver: FakeResizeObserver,
    requestAnimationFrame(fn) { const id = ++rafId; activeRafs.set(id, fn); return id; },
    cancelAnimationFrame(id) { activeRafs.delete(id); },
    setTimeout,
    clearTimeout,
  });
  assert.equal(windowObj.BotFace.stateForPhase("working"), "pencil");
  assert.equal(windowObj.BotFace.stateForPhase("waiting"), "ask");
  assert.equal(windowObj.BotFace.stateForPhase("listening"), "ask");
  assert.equal(windowObj.BotFace.stateForPhase("idle"), "own");
  const mounted = windowObj.BotFace.mount(host, { shape: "starfall", color: "#c49234", size: 36, state: "pencil" });
  assert.ok(observedMutations.length > 0);
  assert.ok(observedMutations.every((m) => !m.opts.subtree));
  assert.ok(canvases.length >= 2);
  assert.ok(canvases.every((c) => c.width !== 1024 && c.height !== 1024));
  const faceCanvas = host.children[0];
  assert.equal(faceCanvas.width, Math.ceil(36 * 1.44 * 2));
  assert.equal(faceCanvas.height, Math.ceil(36 * 1.44 * 2));
  assert.equal(resizeCallbacks.length, 1);
  resizeCallbacks[0]([{ target: host, contentRect: { width: 50, height: 40 } }]);
  assert.equal(faceCanvas.width, Math.ceil(50 * 1.44 * 2));
  assert.equal(faceCanvas.height, Math.ceil(40 * 1.44 * 2));
  assert.equal(activeRafs.size, 1);
  windowObj.BotFace.setVisible(false);
  assert.equal(activeRafs.size, 0);
  windowObj.BotFace.setVisible(true);
  assert.equal(activeRafs.size, 1);
  mounted.destroy();
});

test("unified HUD tools and prefs popovers toggle, sync settings, and close on Escape", async () => {
  const saved = [];
  const h = await hud({
    routes: {
      settings: () => {
        const last = h.calls.at(-1);
        if (last?.method === "POST") saved.push(JSON.parse(last.body));
        return { cursor_speed: "normal", takeover_deadzone_pt: 64, restore_focus: true };
      },
    },
  });
  assert.equal(h.nodes["hud-tools-pop"].hidden, true);
  assert.equal(h.nodes["hud-prefs-pop"].hidden, true);
  h.nodes["btn-tools"].click();
  assert.equal(h.nodes["hud-tools-pop"].hidden, false);
  assert.equal(h.nodes["btn-tools"]["aria-expanded"], "true");
  h.escape();
  assert.equal(h.nodes["hud-tools-pop"].hidden, true);
  h.nodes["btn-prefs"].click();
  await flush();
  assert.equal(h.nodes["hud-prefs-pop"].hidden, false);
  h.nodes["hud-dz-range"].value = "120";
  h.nodes["hud-dz-range"].change();
  await flush();
  assert.equal(h.nodes["hud-dz-val"].textContent, "120pt");
  assert.deepEqual(saved.at(-1), { takeover_deadzone_pt: 120 });
  h.nodes["hud-restore-focus"].click();
  await flush();
  assert.equal(h.nodes["hud-restore-focus"]["aria-checked"], "false");
  assert.deepEqual(saved.at(-1), { restore_focus: false });
  h.escape();
  assert.equal(h.nodes["hud-prefs-pop"].hidden, true);
});
