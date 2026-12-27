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

async function hud({ chat = false, ask, observe, approve } = {}) {
  const nodes = Object.fromEntries(Array.from(html.matchAll(/id="([\w-]+)"/g), ([, id]) => [id, node()]));
  const window = node();
  const calls = [], messages = [], timers = new Map();
  const fetch = async (url, options) => {
    const path = url.split("/").pop();
    calls.push({ path, ...options });
    const data = await (path === "ask" ? ask?.() : path === "approve" ? approve?.() : path === "observe" ? (observe?.() ?? { nodes: [] }) : {});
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
    async submit() {
      nodes["pill-input"].value = "compare";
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
