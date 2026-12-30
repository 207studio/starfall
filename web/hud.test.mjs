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

async function hud({ chat = false, ask, observe, approve, routes = {}, secret } = {}) {
  const nodes = Object.fromEntries(Array.from(html.matchAll(/id="([\w-]+)"/g), ([, id]) => [id, node()]));
  const window = node();
  window.STARFALL_SECRET = secret;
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
    window, fetch, AbortController,
    document: { getElementById: id => nodes[id], createElement: node },
    setTimeout(fn, delay) { timers.set(fn, delay); return fn; },
    clearTimeout(fn) { timers.delete(fn); },
  });
  await flush();
  return {
    window, nodes, calls, messages,
    fire(delay) {
      for (const [fn, ms] of [...timers]) if (ms === delay) { timers.delete(fn); fn(); }
    },
    escape() { window.keydown({ key: "Escape", preventDefault() {} }); },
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
