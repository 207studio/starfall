#include <windows.h>
#include <objbase.h>
#include <objidl.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <uiautomation.h>
#include <winhttp.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cwchar>
#include <deque>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <system_error>
#include <thread>
#include <utility>
#include <vector>
namespace Gdiplus {
using std::max;
using std::min;
}
#include <gdiplus.h>
#include "WebView2.h"
#include "overlay_core.h"
#include "win_util.h"

namespace {

using sfo::Json;

std::string g_home = "http://127.0.0.1:4317/";
std::string g_origin = "http://127.0.0.1:4317";
constexpr wchar_t kDragScript[] =
    L"addEventListener('mousedown',e=>{if(e.button===0&&e.target.closest('.hud-bar')&&!e.target.closest('input,select,button,a'))"
    L"chrome.webview.postMessage({id:0,method:'window.drag'})});";

constexpr char kBridgeScript[] = R"JS(
window.webkit = { messageHandlers: { starfallHud: { postMessage(m) {
  chrome.webview.postMessage({ id: 0, method: 'hud.bridge', params: m });
} } } };
)JS";

constexpr IID kEnvironmentCompleted = {0x4e8a3389, 0xc9d8, 0x4bd2, {0xb6, 0xb5, 0x12, 0x4f, 0xee, 0x6c, 0xc1, 0x4d}};
constexpr IID kControllerCompleted = {0x6c4819f3, 0xc9b7, 0x4260, {0x81, 0x27, 0xc9, 0xf5, 0xbd, 0xe7, 0xf6, 0x8c}};
constexpr IID kController2 = {0xc979903e, 0xd4ca, 0x4228, {0x92, 0xeb, 0x47, 0xee, 0x3f, 0xa9, 0x6e, 0xab}};
constexpr IID kMessageReceived = {0x57213f19, 0x00e6, 0x49fa, {0x8e, 0x07, 0x89, 0x8e, 0xa0, 0x1e, 0xcb, 0xd2}};
constexpr IID kNavigationStarting = {0x9adbe429, 0xf36d, 0x432b, {0x9d, 0xdc, 0xf8, 0x88, 0x1f, 0xbd, 0x76, 0xe3}};
constexpr IID kNavigationCompleted = {0xd33a35bf, 0x1c49, 0x4f98, {0x93, 0xab, 0x00, 0x6e, 0x05, 0x33, 0xfe, 0x1c}};
constexpr IID kNewWindowRequested = {0xd4c185fe, 0xc81c, 0x4989, {0x97, 0xaf, 0x2d, 0x3f, 0xa7, 0xab, 0x56, 0x51}};

template <class Interface, class First, class Second>
class Handler final : public Interface {
public:
    Handler(const IID& id, std::function<HRESULT(First, Second)> run) : iid(id), body(std::move(run)) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** out) override {
        if (!IsEqualIID(id, iid) && !IsEqualIID(id, IID_IUnknown)) {
            *out = nullptr;
            return E_NOINTERFACE;
        }
        *out = static_cast<Interface*>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs); }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG left = InterlockedDecrement(&refs);
        if (!left) delete this;
        return left;
    }
    HRESULT STDMETHODCALLTYPE Invoke(First first, Second second) override { return body(first, second); }

private:
    ~Handler() = default;
    const IID iid;
    std::function<HRESULT(First, Second)> body;
    LONG refs = 1;
};

template <class Interface, class First, class Second>
class Callback {
public:
    Callback(const IID& id, std::function<HRESULT(First, Second)> run)
        : handler(new Handler<Interface, First, Second>(id, std::move(run))) {}
    Callback(const Callback&) = delete;
    Callback& operator=(const Callback&) = delete;
    ~Callback() { handler->Release(); }
    operator Interface*() const { return handler; }

private:
    Handler<Interface, First, Second>* handler;
};

constexpr UINT kToggleMessage = WM_APP + 7;
constexpr UINT kInterveneMessage = WM_APP + 8;
constexpr UINT kBridgeReplyMessage = WM_APP + 9;
constexpr UINT kDoubleEscMessage = WM_APP + 10;
constexpr UINT_PTR kPickTimer = 1;
constexpr UINT kPickDelay = 3000;
constexpr std::size_t kReplyLimit = 8 * 1024 * 1024;
constexpr double kSafeInteger = 9007199254740991.0;

HWND g_window = nullptr;
bool g_chord_latched = false;
sfo::DoubleEscDetector g_escape;
bool g_escape_down = false;
ICoreWebView2Controller* g_controller = nullptr;
ICoreWebView2* g_view = nullptr;
const wchar_t* g_notice = L"Loading Starfall\x2026";
bool g_falling_back = false;
bool g_agent_running = false;
bool g_agent_busy = false;
HHOOK g_mouse_hook = nullptr;
unsigned long long g_generation = 0;

struct Motion {
    LONG dx = 0, dy = 0;
    DWORD last = 0;
};
Motion g_motion;
double g_deadzone_pt = 64.0;

std::string take(LPWSTR text) {
    const std::string out = sfw::narrow(text);
    CoTaskMemFree(text);
    return out;
}

INPUT key_input(WORD vk, WORD scan, DWORD flags) {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = scan;
    in.ki.dwFlags = flags;
    in.ki.dwExtraInfo = sfo::kInputMarker;
    return in;
}

bool send(std::vector<INPUT>& inputs) {
    return inputs.empty() || SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT)) == inputs.size();
}

bool type_text(const std::string& text) {
    std::vector<INPUT> inputs;
    for (const wchar_t c : sfw::widen(text)) {
        if (c == L'\r') continue;
        const WORD vk = c == L'\n' ? VK_RETURN : c == L'\t' ? VK_TAB : 0;
        const WORD scan = vk ? 0 : static_cast<WORD>(c);
        const DWORD flags = vk ? 0 : KEYEVENTF_UNICODE;
        inputs.push_back(key_input(vk, scan, flags));
        inputs.push_back(key_input(vk, scan, flags | KEYEVENTF_KEYUP));
    }
    return send(inputs);
}

bool press(const sfo::Chord& chord) {
    std::vector<INPUT> inputs;
    for (const auto m : chord.modifiers) inputs.push_back(key_input(m, 0, 0));
    inputs.push_back(key_input(chord.key, 0, 0));
    inputs.push_back(key_input(chord.key, 0, KEYEVENTF_KEYUP));
    for (auto m = chord.modifiers.rbegin(); m != chord.modifiers.rend(); ++m) inputs.push_back(key_input(*m, 0, KEYEVENTF_KEYUP));
    return send(inputs);
}

bool click(int x, int y, const std::string& button) {
    DWORD down = 0, up = 0;
    const bool swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
    if (button == "middle") {
        down = MOUSEEVENTF_MIDDLEDOWN;
        up = MOUSEEVENTF_MIDDLEUP;
    } else if (button == "left" || button == "right") {
        const bool physical_left = (button == "left") != swapped;
        down = physical_left ? MOUSEEVENTF_LEFTDOWN : MOUSEEVENTF_RIGHTDOWN;
        up = physical_left ? MOUSEEVENTF_LEFTUP : MOUSEEVENTF_RIGHTUP;
    } else {
        return false;
    }
    std::vector<INPUT> inputs(3);
    for (auto& in : inputs) {
        in.type = INPUT_MOUSE;
        in.mi.dwExtraInfo = sfo::kInputMarker;
    }
    inputs[0].mi.dx = sfo::absolute_coordinate(x, GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN));
    inputs[0].mi.dy = sfo::absolute_coordinate(y, GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    inputs[0].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    inputs[1].mi.dwFlags = down;
    inputs[2].mi.dwFlags = up;
    return send(inputs);
}

bool clipboard_write(const std::string& text) {
    const std::wstring wide = sfw::widen(text);
    const std::size_t bytes = (wide.size() + 1) * sizeof(wchar_t);
    if (!OpenClipboard(g_window)) return false;
    bool ok = false;
    const HGLOBAL memory = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (memory) {
        if (void* target = GlobalLock(memory)) {
            CopyMemory(target, wide.c_str(), bytes);
            GlobalUnlock(memory);
            ok = EmptyClipboard() && SetClipboardData(CF_UNICODETEXT, memory);
        }
        if (!ok) GlobalFree(memory);
    }
    CloseClipboard();
    return ok;
}

bool clipboard_read(std::string& out) {
    if (!OpenClipboard(g_window)) return false;
    bool ok = false;
    if (const HANDLE data = GetClipboardData(CF_UNICODETEXT)) {
        if (const auto* text = static_cast<const wchar_t*>(GlobalLock(data))) {
            const std::size_t most = GlobalSize(data) / sizeof(wchar_t);
            std::size_t n = 0;
            while (n < most && text[n]) ++n;
            out = sfw::narrow(std::wstring(text, n).c_str());
            GlobalUnlock(data);
            ok = true;
        }
    }
    CloseClipboard();
    return ok;
}

bool inspect(POINT point, std::string& out) {
    IUIAutomation* automation = nullptr;
    if (FAILED(CoCreateInstance(__uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER, __uuidof(IUIAutomation),
                                reinterpret_cast<void**>(&automation))))
        return false;
    IUIAutomationElement* element = nullptr;
    bool ok = false;
    if (SUCCEEDED(automation->ElementFromPoint(point, &element)) && element) {
        BSTR name = nullptr;
        CONTROLTYPEID type = 0;
        RECT r{};
        element->get_CurrentName(&name);
        element->get_CurrentControlType(&type);
        element->get_CurrentBoundingRectangle(&r);
        out = "{\"name\":" + sfo::quote_json(sfw::narrow(name)) + ",\"control_type\":" + std::to_string(type) +
              ",\"rect\":{\"x\":" + std::to_string(r.left) + ",\"y\":" + std::to_string(r.top) +
              ",\"w\":" + std::to_string(r.right - r.left) + ",\"h\":" + std::to_string(r.bottom - r.top) + "}}";
        SysFreeString(name);
        element->Release();
        ok = true;
    }
    automation->Release();
    return ok;
}

bool g_was_visible = false;
bool g_yielding_focus = false;

void yield_focus() {
    g_was_visible = IsWindowVisible(g_window) != FALSE;
    if (GetForegroundWindow() != g_window) return;
    g_yielding_focus = true;
    ShowWindow(g_window, SW_HIDE);
    g_yielding_focus = false;
    Sleep(120);
}

void restore() {
    if (g_was_visible && !IsWindowVisible(g_window)) {
        g_yielding_focus = true;
        ShowWindow(g_window, SW_SHOWNOACTIVATE);
        g_yielding_focus = false;
    }
}

void intervene(bool emergency = false) {
    if (!emergency && !g_agent_running) return;
    g_agent_running = false;
    if (HANDLE stop = OpenEventW(EVENT_MODIFY_STATE, FALSE, sfo::kStopEvent)) {
        SetEvent(stop);
        CloseHandle(stop);
    }
    PostMessageW(g_window, emergency ? kDoubleEscMessage : kInterveneMessage, 0, 0);
}

LRESULT CALLBACK mouse(int code, WPARAM wparam, LPARAM lparam) {
    if (code == HC_ACTION && g_agent_running) {
        const MSLLHOOKSTRUCT& info = *reinterpret_cast<const MSLLHOOKSTRUCT*>(lparam);
        RECT own{};
        const bool inside = IsWindowVisible(g_window) && GetWindowRect(g_window, &own) && PtInRect(&own, info.pt);
        if (!(info.flags & LLMHF_INJECTED) && !inside) {
            POINT from{};
            if (wparam != WM_MOUSEMOVE) {
                intervene();
            } else if (GetCursorPos(&from)) {
                if (g_deadzone_pt > 0.0) {
                    if (info.time - g_motion.last >= 250) g_motion = Motion();
                    g_motion.last = info.time;
                    g_motion.dx += info.pt.x - from.x;
                    g_motion.dy += info.pt.y - from.y;
                    const UINT dpi = g_window ? GetDpiForWindow(g_window) : 96;
                    const double scale = dpi > 0 ? static_cast<double>(dpi) / 96.0 : 1.0;
                    if (std::hypot(g_motion.dx, g_motion.dy) >= g_deadzone_pt * scale) intervene();
                }
            }
        }
    }
    return CallNextHookEx(nullptr, code, wparam, lparam);
}

void set_running(bool running) {
    g_agent_running = running;
    g_motion = Motion();
    if (running && !g_mouse_hook) g_mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, mouse, GetModuleHandleW(nullptr), 0);
    if (!running && g_mouse_hook) {
        UnhookWindowsHookEx(g_mouse_hook);
        g_mouse_hook = nullptr;
    }
}

std::string environment(const wchar_t* name) {
    const DWORD size = GetEnvironmentVariableW(name, nullptr, 0);
    if (!size) return std::string();
    std::wstring value(size, L'\0');
    const DWORD copied = GetEnvironmentVariableW(name, &value[0], size);
    return copied < size ? sfw::narrow(value.c_str()) : std::string();
}

struct BridgeJob {
    std::atomic<bool> cancelled{false};
    HINTERNET request = nullptr;
};
using JobRef = std::shared_ptr<BridgeJob>;

struct Worker {
    std::thread thread;
    std::shared_ptr<std::atomic<bool>> done;
};

std::mutex g_bridge_mutex;
std::map<long long, JobRef> g_bridge_jobs;
std::deque<std::function<void()>> g_ui_tasks;
std::vector<Worker> g_workers;
std::vector<sfo::PickedTarget> g_picked_targets;
bool g_picking = false;
JobRef g_pick_job;

void run_script(const std::string& script) {
    if (g_view) g_view->ExecuteScript(sfw::widen(script).c_str(), nullptr);
}

void notify_visible(bool visible) {
    run_script(sfo::visible_script(visible));
}

void post_task(std::function<void()> task) {
    {
        const std::lock_guard<std::mutex> lock(g_bridge_mutex);
        g_ui_tasks.push_back(std::move(task));
    }
    PostMessageW(g_window, kBridgeReplyMessage, 0, 0);
}

void run_tasks() {
    std::deque<std::function<void()>> tasks;
    {
        const std::lock_guard<std::mutex> lock(g_bridge_mutex);
        tasks.swap(g_ui_tasks);
    }
    for (const auto& task : tasks) task();
}

bool spawn(std::function<void()> work) {
    for (auto worker = g_workers.begin(); worker != g_workers.end();) {
        if (!*worker->done) {
            ++worker;
            continue;
        }
        worker->thread.join();
        worker = g_workers.erase(worker);
    }
    const auto done = std::make_shared<std::atomic<bool>>(false);
    try {
        std::thread thread([work = std::move(work), done] {
            work();
            *done = true;
        });
        g_workers.push_back({std::move(thread), done});
    } catch (const std::system_error&) {
        return false;
    }
    return true;
}

void join_workers() {
    for (Worker& worker : g_workers) worker.thread.join();
    g_workers.clear();
}

void close_request(BridgeJob& job) {
    if (job.request) WinHttpCloseHandle(job.request);
    job.request = nullptr;
}

void cancel_job(BridgeJob& job) {
    const std::lock_guard<std::mutex> lock(g_bridge_mutex);
    job.cancelled = true;
    close_request(job);
}

void cancel_bridge(long long id) {
    JobRef job;
    {
        const std::lock_guard<std::mutex> lock(g_bridge_mutex);
        const auto found = g_bridge_jobs.find(id);
        if (found == g_bridge_jobs.end()) return;
        job = found->second;
        g_bridge_jobs.erase(found);
    }
    cancel_job(*job);
}

JobRef begin_job(long long id) {
    cancel_bridge(id);
    const JobRef job = std::make_shared<BridgeJob>();
    const std::lock_guard<std::mutex> lock(g_bridge_mutex);
    g_bridge_jobs[id] = job;
    return job;
}

bool finish_job(long long id, const JobRef& job) {
    const std::lock_guard<std::mutex> lock(g_bridge_mutex);
    const auto found = g_bridge_jobs.find(id);
    if (found == g_bridge_jobs.end() || found->second != job) return false;
    g_bridge_jobs.erase(found);
    return !job->cancelled;
}

struct HttpCall {
    std::string host;
    std::uint16_t port = 0;
    std::string method, path;
    const wchar_t* headers = nullptr;
    std::string body;
    int timeout_ms = 15000;
};

struct HttpResult {
    bool ok = false;
    int status = 0;
    std::string text = "{}";
};

struct HttpSignal {
    HANDLE progress = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    HANDLE closed = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    std::atomic<DWORD> status{0};
    std::atomic<DWORD> size{0};
    std::vector<char> buffer = std::vector<char>(65536);

    HttpSignal() = default;
    HttpSignal(const HttpSignal&) = delete;
    HttpSignal& operator=(const HttpSignal&) = delete;
    ~HttpSignal() {
        if (progress) CloseHandle(progress);
        if (closed) CloseHandle(closed);
    }
};

struct HttpCloser {
    void operator()(void* handle) const { WinHttpCloseHandle(handle); }
};
using HttpHandle = std::unique_ptr<void, HttpCloser>;

void CALLBACK http_event(HINTERNET, DWORD_PTR context, DWORD status, LPVOID, DWORD size) {
    auto* signal = reinterpret_cast<HttpSignal*>(context);
    if (!signal || status == WINHTTP_CALLBACK_STATUS_HANDLE_CREATED) return;
    if (status == WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING) {
        SetEvent(signal->closed);
        return;
    }
    signal->size = size;
    signal->status = status;
    SetEvent(signal->progress);
}

bool arm(HINTERNET request, HttpSignal& signal, int timeout_ms) {
    DWORD_PTR context = reinterpret_cast<DWORD_PTR>(&signal);
    DWORD headers_timeout = static_cast<DWORD>(timeout_ms);
    if (!WinHttpSetTimeouts(request, timeout_ms, timeout_ms, timeout_ms, timeout_ms) ||
        !WinHttpSetOption(request, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, &headers_timeout, sizeof(headers_timeout)) ||
        !WinHttpSetOption(request, WINHTTP_OPTION_CONTEXT_VALUE, &context, sizeof(context)))
        return false;
    const auto previous =
        WinHttpSetStatusCallback(request, http_event, WINHTTP_CALLBACK_FLAG_ALL_COMPLETIONS | WINHTTP_CALLBACK_FLAG_HANDLES, 0);
    return reinterpret_cast<INT_PTR>(previous) != -1;
}

template <class Call>
bool with_request(BridgeJob& job, Call call) {
    const std::lock_guard<std::mutex> lock(g_bridge_mutex);
    return job.request && call(job.request);
}

template <class Call>
bool advance(BridgeJob& job, HttpSignal& signal, DWORD expected, Call call) {
    signal.status = 0;
    if (!with_request(job, call)) return false;
    const HANDLE events[] = {signal.progress, signal.closed};
    WaitForMultipleObjects(2, events, FALSE, INFINITE);
    return signal.status == expected;
}

void exchange(BridgeJob& job, HttpSignal& signal, const HttpCall& call, HttpResult& out) {
    const DWORD header_length = call.headers ? static_cast<DWORD>(-1) : 0;
    const DWORD length = static_cast<DWORD>(call.body.size());
    void* const body = length ? const_cast<char*>(call.body.data()) : nullptr;
    if (!advance(job, signal, WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE, [&](HINTERNET request) {
            return WinHttpSendRequest(request, call.headers, header_length, body, length, length, 0) != FALSE;
        }))
        return;
    if (!advance(job, signal, WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE,
                 [](HINTERNET request) { return WinHttpReceiveResponse(request, nullptr) != FALSE; }))
        return;
    DWORD status = 0, size = sizeof(status);
    if (!with_request(job, [&](HINTERNET request) {
            return WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX,
                                       &status, &size, WINHTTP_NO_HEADER_INDEX) != FALSE;
        }))
        return;
    out.status = static_cast<int>(status);
    std::string text;
    for (;;) {
        if (!advance(job, signal, WINHTTP_CALLBACK_STATUS_READ_COMPLETE, [&](HINTERNET request) {
                return WinHttpReadData(request, signal.buffer.data(), static_cast<DWORD>(signal.buffer.size()), nullptr) != FALSE;
            }))
            return;
        const std::size_t count = signal.size;
        if (!count) break;
        if (count > kReplyLimit - text.size()) return;
        text.append(signal.buffer.data(), count);
    }
    out.ok = status >= 200 && status < 300;
    if (sfo::is_utf8(text)) out.text = std::move(text);
}

HttpResult perform(BridgeJob& job, const HttpCall& call) {
    HttpResult out;
    if (job.cancelled || call.body.size() > MAXLONG) return out;
    const HttpHandle session(
        WinHttpOpen(L"Starfall", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC));
    if (!session) return out;
    const HttpHandle connection(WinHttpConnect(session.get(), sfw::widen(call.host).c_str(), call.port, 0));
    if (!connection) return out;
    HttpSignal signal;
    HttpHandle request(WinHttpOpenRequest(connection.get(), sfw::widen(call.method).c_str(), sfw::widen(call.path).c_str(), nullptr,
                                          WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0));
    if (!request || !signal.progress || !signal.closed || !arm(request.get(), signal, call.timeout_ms)) return out;
    {
        const std::lock_guard<std::mutex> lock(g_bridge_mutex);
        if (!job.cancelled) job.request = request.release();
    }
    if (request) {
        request.reset();
    } else {
        exchange(job, signal, call, out);
        const std::lock_guard<std::mutex> lock(g_bridge_mutex);
        close_request(job);
    }
    WaitForSingleObject(signal.closed, INFINITE);
    return out;
}

void fail_bridge(long long id) {
    run_script(sfo::bridge_reply_script(id, false, 0, "{}"));
}

void deliver(long long id, const JobRef& job, const HttpResult& result) {
    if (job->cancelled) return;
    post_task([id, job, result] {
        if (finish_job(id, job)) run_script(sfo::bridge_reply_script(id, result.ok, result.status, result.text));
    });
}

void start_job(long long id, std::function<HttpResult(BridgeJob&)> work) {
    const JobRef job = begin_job(id);
    if (!spawn([id, job, work = std::move(work)] { deliver(id, job, work(*job)); }) && finish_job(id, job)) fail_bridge(id);
}

HttpCall constellation_call(const std::string& method, const std::string& path, int timeout_ms) {
    HttpCall call;
    call.host = "127.0.0.1";
    call.port = sfo::parse_port_or_default(environment(L"CONSTELLATION_PORT"), 4207);
    call.method = method;
    call.path = path;
    call.timeout_ms = timeout_ms;
    return call;
}

void constellation(long long id, const Json& params) {
    std::string path, raw, method;
    sfo::read::text(params.get("path"), path);
    sfo::read::text(params.get("method"), raw);
    if (!sfo::is_valid_constellation_path(path) || !sfo::normalize_http_method(raw, method)) {
        fail_bridge(id);
        return;
    }
    HttpCall call = constellation_call(method, path, path == "/api/chat" ? 120000 : 15000);
    if (method != "GET" && sfo::read::text(params.get("body"), call.body)) call.headers = L"Content-Type: application/json";
    start_job(id, [call = std::move(call)](BridgeJob& job) { return perform(job, call); });
}

bool g_gdiplus_ready = false;

class GdiplusGuard {
public:
    GdiplusGuard() {
        const Gdiplus::GdiplusStartupInput startup;
        started = Gdiplus::GdiplusStartup(&token, &startup, nullptr) == Gdiplus::Ok;
        g_gdiplus_ready = started;
    }
    GdiplusGuard(const GdiplusGuard&) = delete;
    GdiplusGuard& operator=(const GdiplusGuard&) = delete;
    void shutdown() {
        g_gdiplus_ready = false;
        if (started) {
            Gdiplus::GdiplusShutdown(token);
            started = false;
        }
    }
    ~GdiplusGuard() { shutdown(); }

private:
    ULONG_PTR token = 0;
    bool started = false;
};

bool find_encoder(const wchar_t* mime, CLSID& out) {
    UINT count = 0, bytes = 0;
    if (Gdiplus::GetImageEncodersSize(&count, &bytes) != Gdiplus::Ok || !count || !bytes) return false;
    std::vector<BYTE> storage(bytes);
    auto* info = reinterpret_cast<Gdiplus::ImageCodecInfo*>(storage.data());
    if (Gdiplus::GetImageEncoders(count, bytes, info) != Gdiplus::Ok) return false;
    for (UINT i = 0; i < count; ++i) {
        if (info[i].MimeType && std::wcscmp(info[i].MimeType, mime) == 0) {
            out = info[i].Clsid;
            return true;
        }
    }
    return false;
}

const CLSID& png_encoder() {
    static CLSID png = {0x557CF406, 0x1A04, 0x11D3, {0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E}};
    static std::once_flag once;
    std::call_once(once, [] { find_encoder(L"image/png", png); });
    return png;
}

std::string encode_png(int width, int height, void* pixels) {
    static std::mutex gdiplus_mutex;
    const std::lock_guard<std::mutex> lock(gdiplus_mutex);
    std::string out;
    IStream* stream = nullptr;
    if (!g_gdiplus_ready || FAILED(CreateStreamOnHGlobal(nullptr, TRUE, &stream))) return out;
    const CLSID& png = png_encoder();
    {
        Gdiplus::Bitmap image(width, height, width * 4, PixelFormat32bppRGB, static_cast<BYTE*>(pixels));
        STATSTG stat{};
        HGLOBAL memory = nullptr;
        if (image.Save(stream, &png, nullptr) == Gdiplus::Ok && SUCCEEDED(stream->Stat(&stat, STATFLAG_NONAME)) &&
            SUCCEEDED(GetHGlobalFromStream(stream, &memory))) {
            if (const auto* bytes = static_cast<const char*>(GlobalLock(memory))) {
                out.assign(bytes, static_cast<std::size_t>(stat.cbSize.QuadPart));
                GlobalUnlock(memory);
            }
        }
    }
    stream->Release();
    return out;
}

std::string capture_png(const sfo::Rect& area) {
    std::string out;
    if (area.w > 32767 || area.h > 32767) return out;
    const int width = static_cast<int>(area.w), height = static_cast<int>(area.h);
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(info.bmiHeader);
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    const HDC screen = GetDC(nullptr);
    if (!screen) return out;
    const HDC memory = CreateCompatibleDC(screen);
    void* pixels = nullptr;
    const HBITMAP bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &pixels, nullptr, 0);
    if (memory && bitmap && pixels) {
        const HGDIOBJ previous = SelectObject(memory, bitmap);
        const bool copied = BitBlt(memory, 0, 0, width, height, screen, area.x, area.y, SRCCOPY | CAPTUREBLT) != FALSE;
        GdiFlush();
        SelectObject(memory, previous);
        if (copied) out = encode_png(width, height, pixels);
    }
    if (bitmap) DeleteObject(bitmap);
    if (memory) DeleteDC(memory);
    ReleaseDC(nullptr, screen);
    return out;
}

void capture_upload(long long id, const Json& params) {
    sfo::Rect area;
    std::string name = "region.png";
    sfo::read::text(params.get("name"), name);
    if (!sfo::read::rect(params, area) || area.w <= 1 || area.h <= 1 || !(g_agent_busy || g_agent_running) || !IsWindowVisible(g_window) ||
        !sfo::matches_picked_target(g_picked_targets, area)) {
        fail_bridge(id);
        return;
    }
    HttpCall call = constellation_call("POST", "/api/attachments?name=" + sfo::percent_encode_component(name), 20000);
    call.headers = L"Content-Type: image/png";
    start_job(id, [call = std::move(call), area](BridgeJob& job) {
        HttpCall upload = call;
        if (!job.cancelled) upload.body = capture_png(area);
        return upload.body.empty() ? HttpResult() : perform(job, upload);
    });
}

void push_targets(bool preview) {
    run_script("window.__starfallTargets && window.__starfallTargets(" + sfo::picked_targets_json(g_picked_targets) + "," +
               (preview ? "true" : "false") + ")");
}

void end_pick() {
    g_pick_job.reset();
    g_picking = false;
    push_targets(false);
}

bool cancel_pick(bool announce) {
    if (!g_picking) return false;
    KillTimer(g_window, kPickTimer);
    if (g_pick_job) cancel_job(*g_pick_job);
    g_pick_job.reset();
    g_picking = false;
    if (announce) push_targets(false);
    return true;
}

void begin_pick() {
    if (g_picking) return;
    g_picking = true;
    push_targets(true);
    if (!SetTimer(g_window, kPickTimer, kPickDelay, nullptr)) end_pick();
}

void resolve_pick() {
    KillTimer(g_window, kPickTimer);
    if (!g_picking || g_pick_job) return;
    HttpCall call;
    call.method = "GET";
    call.path = "/v1/starfall/cursor-context";
    if (!sfo::parse_loopback_host_port(g_origin, call.host, call.port)) {
        end_pick();
        return;
    }
    const JobRef job = std::make_shared<BridgeJob>();
    g_pick_job = job;
    const bool started = spawn([job, call] {
        const HttpResult result = perform(*job, call);
        sfo::PickedTarget target;
        const bool found = result.ok && result.status == 200 && sfo::parse_cursor_target(result.text, target);
        target.observed_at_ms =
            std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count();
        if (job->cancelled) return;
        post_task([job, found, target] {
            if (g_pick_job != job) return;
            if (found) g_picked_targets.push_back(target);
            end_pick();
        });
    });
    if (!started) end_pick();
}

void reset_bridge() {
    cancel_pick(false);
    std::map<long long, JobRef> jobs;
    {
        const std::lock_guard<std::mutex> lock(g_bridge_mutex);
        jobs.swap(g_bridge_jobs);
    }
    for (const auto& entry : jobs) cancel_job(*entry.second);
    g_picked_targets.clear();
    g_agent_busy = false;
}

bool handle_bridge(const Json& params) {
    std::string op;
    if (!sfo::read::text(params.get("op"), op)) return false;
    const auto flag = [&](const char* key) {
        const Json* v = params.get(key);
        return v && v->type == Json::Bool && v->boolean;
    };
    double number = 0;
    if (op == "constellation" || op == "captureUpload" || op == "cancelBridge") {
        if (!sfo::read::integer(params.get("id"), -kSafeInteger, kSafeInteger, number)) return false;
        const long long id = static_cast<long long>(number);
        if (op == "constellation") constellation(id, params);
        else if (op == "captureUpload") capture_upload(id, params);
        else cancel_bridge(id);
    } else if (op == "pickTarget" || op == "pickRegion") {
        begin_pick();
    } else if (op == "restoreFocus") {
        if (!cancel_pick(true)) ShowWindow(g_window, SW_HIDE);
    } else if (op == "removeTarget") {
        if (!sfo::read::integer(params.get("index"), 0, static_cast<double>(g_picked_targets.size()) - 1, number)) return false;
        g_picked_targets.erase(g_picked_targets.begin() + static_cast<std::ptrdiff_t>(number));
    } else if (op == "clearTargets") {
        g_picked_targets.clear();
    } else if (op == "setRunning") {
        set_running(flag("running"));
    } else if (op == "setTakeoverDeadzone") {
        double pt = 64.0;
        if (sfo::read::integer(params.get("pt"), 0, 200, pt)) {
            g_deadzone_pt = pt;
            g_motion = Motion();
        }
    } else if (op == "setBusy") {
        g_agent_busy = flag("busy");
        if (g_agent_busy) cancel_pick(true);
    } else {
        return false;
    }
    return true;
}

void reply(const std::string& id, bool ok, const std::string& value) {
    const std::string json = "{\"id\":" + id + ",\"ok\":" + (ok ? "true" : "false") + ",\"value\":" + value + "}";
    if (g_view) g_view->PostWebMessageAsJson(sfw::widen(json).c_str());
}

void handle_message(const std::string& message) {
    Json root;
    if (!sfo::JsonParser::parse(message, root)) return;
    const Json* id = root.get("id");
    const Json* method = root.get("method");
    if (!id || id->type != Json::Number || !method || method->type != Json::String) return;
    const Json empty;
    const Json* params = root.get("params") ? root.get("params") : &empty;
    const auto text = [&](const char* key) {
        const Json* v = params->get(key);
        return v && v->type == Json::String ? v->text : std::string();
    };
    double x = 0, y = 0;
    const bool placed = sfo::read::integer(params->get("x"), -65536, 65536, x) && sfo::read::integer(params->get("y"), -65536, 65536, y);
    const std::string tag = std::to_string(static_cast<long long>(id->number >= 0 && id->number < 1e15 ? id->number : 0));
    const std::string& name = method->text;
    bool ok = false;
    std::string value = "null";
    sfo::Chord chord;
    if (name == "window.drag") {
        ReleaseCapture();
        PostMessageW(g_window, WM_NCLBUTTONDOWN, HTCAPTION, 0);
        return;
    } else if (name == "window.hide") {
        ShowWindow(g_window, SW_HIDE);
        ok = true;
    } else if (name == "hud.bridge") {
        ok = handle_bridge(*params);
    } else if (name == "input.type") {
        yield_focus();
        ok = type_text(text("text"));
        restore();
    } else if (name == "input.key" && sfo::parse_chord(text("keys"), chord)) {
        yield_focus();
        ok = press(chord);
        restore();
    } else if (name == "input.click" && placed) {
        yield_focus();
        ok = click(static_cast<int>(x), static_cast<int>(y), params->get("button") ? text("button") : "left");
        restore();
    } else if (name == "clipboard.write" && params->get("text")) {
        ok = clipboard_write(text("text"));
    } else if (name == "clipboard.read") {
        std::string read;
        ok = clipboard_read(read);
        if (ok) value = sfo::quote_json(read);
    } else if (name == "uia.at" && placed) {
        ok = inspect({static_cast<LONG>(x), static_cast<LONG>(y)}, value);
    }
    reply(tag, ok, value);
}

void fit() {
    if (!g_controller) return;
    RECT area;
    GetClientRect(g_window, &area);
    g_controller->put_Bounds(area);
}

void notice(const wchar_t* text) {
    g_notice = text;
    InvalidateRect(g_window, nullptr, TRUE);
}

std::wstring bridge_script() {
    const std::string secret = environment(L"STARFALL_SECRET");
    std::string script = "if (window.top === window && location.origin === " + sfo::quote_json(g_origin) + ") {\n";
    if (!secret.empty()) script += "window.STARFALL_SECRET = " + sfo::quote_json(secret) + ";\n";
    return sfw::widen(script + kBridgeScript + "}");
}

std::wstring fallback_page() {
    return sfw::widen("<!doctype html><meta charset=utf-8><body style='font:14px Segoe UI;background:#1b1838;color:#fff;padding:20px'>"
                      "<p>Starfall is not reachable on " + g_origin.substr(7) +
                      ".</p><p><a style='color:#e9c46a' href='" + g_home + "'>Retry</a></p>");
}

void attach(ICoreWebView2Controller* controller) {
    g_controller = controller;
    g_controller->AddRef();
    ICoreWebView2Controller2* c2 = nullptr;
    if (SUCCEEDED(g_controller->QueryInterface(kController2, reinterpret_cast<void**>(&c2))) && c2) {
        c2->put_DefaultBackgroundColor(COREWEBVIEW2_COLOR{0, 0, 0, 0});
        c2->Release();
    }
    if (FAILED(g_controller->get_CoreWebView2(&g_view)) || !g_view) {
        notice(L"WebView2 failed to start.");
        return;
    }
    EventRegistrationToken token{};
    g_view->AddScriptToExecuteOnDocumentCreated(kDragScript, nullptr);
    g_view->AddScriptToExecuteOnDocumentCreated(bridge_script().c_str(), nullptr);
    g_view->add_WebMessageReceived(
        Callback<ICoreWebView2WebMessageReceivedEventHandler, ICoreWebView2*, ICoreWebView2WebMessageReceivedEventArgs*>(
            kMessageReceived,
            [](ICoreWebView2*, ICoreWebView2WebMessageReceivedEventArgs* args) {
                LPWSTR source = nullptr, json = nullptr;
                if (FAILED(args->get_Source(&source)) || !sfo::same_origin(take(source), g_origin)) return S_OK;
                if (SUCCEEDED(args->get_WebMessageAsJson(&json))) handle_message(take(json));
                return S_OK;
            }),
        &token);
    g_view->add_NavigationStarting(
        Callback<ICoreWebView2NavigationStartingEventHandler, ICoreWebView2*, ICoreWebView2NavigationStartingEventArgs*>(
            kNavigationStarting,
            [](ICoreWebView2*, ICoreWebView2NavigationStartingEventArgs* args) {
                LPWSTR uri = nullptr;
                if (FAILED(args->get_Uri(&uri))) return S_OK;
                const std::string url = take(uri);
                const bool fallback = g_falling_back && url.compare(0, 5, "data:") == 0;
                if (!fallback && !sfo::same_origin(url, g_origin)) {
                    args->put_Cancel(TRUE);
                    return S_OK;
                }
                set_running(false);
                reset_bridge();
                return S_OK;
            }),
        &token);
    g_view->add_NavigationCompleted(
        Callback<ICoreWebView2NavigationCompletedEventHandler, ICoreWebView2*, ICoreWebView2NavigationCompletedEventArgs*>(
            kNavigationCompleted,
            [](ICoreWebView2* view, ICoreWebView2NavigationCompletedEventArgs* args) {
                BOOL success = FALSE;
                args->get_IsSuccess(&success);
                COREWEBVIEW2_WEB_ERROR_STATUS status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                args->get_WebErrorStatus(&status);
                if (!success && status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED) return S_OK;
                if (success || g_falling_back) {
                    const bool loaded = success != FALSE;
                    g_falling_back = false;
                    if (loaded) notify_visible(IsWindowVisible(g_window) != FALSE && !IsIconic(g_window));
                    return S_OK;
                }
                g_falling_back = true;
                view->NavigateToString(fallback_page().c_str());
                return S_OK;
            }),
        &token);
    g_view->add_NewWindowRequested(
        Callback<ICoreWebView2NewWindowRequestedEventHandler, ICoreWebView2*, ICoreWebView2NewWindowRequestedEventArgs*>(
            kNewWindowRequested,
            [](ICoreWebView2*, ICoreWebView2NewWindowRequestedEventArgs* args) {
                args->put_Handled(TRUE);
                return S_OK;
            }),
        &token);
    fit();
    g_view->Navigate(sfw::widen(g_home).c_str());
}

std::wstring beside_executable(const wchar_t* name) {
    wchar_t path[MAX_PATH];
    const DWORD n = GetModuleFileNameW(nullptr, path, MAX_PATH);
    if (!n || n >= MAX_PATH) return std::wstring();
    std::wstring full(path, n);
    return full.substr(0, full.find_last_of(L'\\') + 1) + name;
}

void start_webview() {
    using Create = HRESULT(STDAPICALLTYPE*)(PCWSTR, PCWSTR, ICoreWebView2EnvironmentOptions*,
                                            ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler*);
    const std::wstring loader = beside_executable(L"WebView2Loader.dll");
    const HMODULE module = loader.empty() ? nullptr : LoadLibraryExW(loader.c_str(), nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
    const auto create = module ? reinterpret_cast<Create>(reinterpret_cast<void*>(
                                     GetProcAddress(module, "CreateCoreWebView2EnvironmentWithOptions")))
                               : nullptr;
    if (!create) {
        notice(L"WebView2Loader.dll is missing next to starfall-hud.exe.");
        return;
    }
    wchar_t local[MAX_PATH];
    const DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", local, MAX_PATH);
    const std::wstring data = n && n < MAX_PATH ? std::wstring(local) + L"\\Starfall\\WebView2" : std::wstring();
    const HRESULT started = create(
        nullptr, data.empty() ? nullptr : data.c_str(), nullptr,
        Callback<ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler, HRESULT, ICoreWebView2Environment*>(
            kEnvironmentCompleted, [](HRESULT result, ICoreWebView2Environment* environment) {
                if (FAILED(result) || !environment) {
                    notice(L"The WebView2 Runtime is not available.");
                    return S_OK;
                }
                return environment->CreateCoreWebView2Controller(
                    g_window,
                    Callback<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler, HRESULT, ICoreWebView2Controller*>(
                        kControllerCompleted, [](HRESULT status, ICoreWebView2Controller* controller) {
                            if (FAILED(status) || !controller) notice(L"WebView2 failed to start.");
                            else attach(controller);
                            return S_OK;
                        }));
            }));
    if (FAILED(started)) notice(L"The WebView2 Runtime is not available.");
}

void dock() {
    POINT cursor{};
    GetCursorPos(&cursor);
    MONITORINFO monitor{};
    monitor.cbSize = sizeof(monitor);
    if (!GetMonitorInfoW(MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY), &monitor)) return;
    const RECT work = monitor.rcWork;
    SetWindowPos(g_window, nullptr, work.left, work.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    const int dpi = static_cast<int>(GetDpiForWindow(g_window));
    const int w = MulDiv(560, dpi, 96), h = MulDiv(220, dpi, 96);
    SetWindowPos(g_window, nullptr, work.left + (work.right - work.left - w) / 2, work.bottom - h - MulDiv(24, dpi, 96), w, h,
                 SWP_NOZORDER | SWP_NOACTIVATE);
}

void toggle() {
    if (IsWindowVisible(g_window) && !IsIconic(g_window)) {
        ShowWindow(g_window, SW_HIDE);
        return;
    }
    if (IsIconic(g_window)) ShowWindow(g_window, SW_SHOWNOACTIVATE);
    dock();
    ShowWindow(g_window, SW_SHOW);
    SetForegroundWindow(g_window);
    if (g_controller) g_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
}

LRESULT CALLBACK keyboard(int code, WPARAM wparam, LPARAM lparam) {
    if (code == HC_ACTION) {
        const KBDLLHOOKSTRUCT& key = *reinterpret_cast<const KBDLLHOOKSTRUCT*>(lparam);
        if (key.dwExtraInfo == sfo::kInputMarker || (key.flags & LLKHF_INJECTED))
            return CallNextHookEx(nullptr, code, wparam, lparam);
        const bool down = wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN;
        const bool repeat = key.vkCode == VK_ESCAPE && g_escape_down;
        if (key.vkCode == VK_ESCAPE) g_escape_down = down;
        if (down && !repeat) {
            if (g_escape.on_key_down(key.vkCode, static_cast<double>(key.time) / 1000.0)) intervene(true);
            else if (GetForegroundWindow() != g_window) intervene();
        }
        const bool shift = key.vkCode == VK_LSHIFT || key.vkCode == VK_RSHIFT;
        if (shift && down) {
            const int other = key.vkCode == VK_LSHIFT ? VK_RSHIFT : VK_LSHIFT;
            if (!(GetAsyncKeyState(other) & 0x8000)) {
                g_chord_latched = false;
            } else if (!g_chord_latched) {
                g_chord_latched = true;
                PostMessageW(g_window, kToggleMessage, 0, 0);
            }
        } else if (shift && (wparam == WM_KEYUP || wparam == WM_SYSKEYUP)) {
            g_chord_latched = false;
        }
    }
    return CallNextHookEx(nullptr, code, wparam, lparam);
}

LRESULT CALLBACK procedure(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
        case kToggleMessage:
            toggle();
            return 0;
        case kDoubleEscMessage:
        case kInterveneMessage: {
            set_running(false);
            const std::string generation = std::to_string(++g_generation);
            const std::string fallback = "window.__starfallUserIntervened && window.__starfallUserIntervened(" + generation + ")";
            const std::string script = message == kDoubleEscMessage
                ? "window.__starfallDoubleEsc ? window.__starfallDoubleEsc(" + generation + ") : (" + fallback + ")"
                : fallback;
            if (g_view) g_view->ExecuteScript(sfw::widen(script).c_str(), nullptr);
            return 0;
        }
        case kBridgeReplyMessage:
            run_tasks();
            return 0;
        case WM_TIMER:
            if (wparam != kPickTimer) return DefWindowProcW(window, message, wparam, lparam);
            resolve_pick();
            return 0;
        case WM_SHOWWINDOW:
            if (!g_yielding_focus) notify_visible(wparam != FALSE);
            return DefWindowProcW(window, message, wparam, lparam);
        case WM_SIZE:
            fit();
            return 0;
        case WM_SETFOCUS:
            if (g_controller) g_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            return 0;
        case WM_MOVE:
            if (g_controller) g_controller->NotifyParentWindowPositionChanged();
            return 0;
        case WM_DPICHANGED: {
            const RECT* r = reinterpret_cast<const RECT*>(lparam);
            SetWindowPos(window, nullptr, r->left, r->top, r->right - r->left, r->bottom - r->top, SWP_NOZORDER | SWP_NOACTIVATE);
            return 0;
        }
        case WM_PAINT: {
            PAINTSTRUCT paint;
            const HDC dc = BeginPaint(window, &paint);
            RECT area;
            GetClientRect(window, &area);
            SetBkMode(dc, TRANSPARENT);
            DrawTextW(dc, g_notice, -1, &area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            EndPaint(window, &paint);
            return 0;
        }
        case WM_DESTROY:
            set_running(false);
            reset_bridge();
            if (g_controller) g_controller->Close();
            PostQuitMessage(0);
            return 0;
        default:
            return DefWindowProcW(window, message, wparam, lparam);
    }
}

bool configure() {
    int count = 0;
    wchar_t** args = CommandLineToArgvW(GetCommandLineW(), &count);
    if (!args) return true;
    bool ok = true;
    for (int i = 1; i < count; ++i) {
        if (std::wstring(args[i]) != L"--url") continue;
        const std::string url = ++i < count ? sfw::narrow(args[i]) : std::string();
        ok = sfo::is_loopback_url(url);
        if (!ok) break;
        g_home = url;
        g_origin = sfo::origin_of(url);
    }
    LocalFree(args);
    return ok;
}

}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR, int) {
    if (!configure()) return 2;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return 1;
    GdiplusGuard gdiplus;
    SetEnvironmentVariableW(L"WEBVIEW2_DEFAULT_BACKGROUND_COLOR", L"0");
    WNDCLASSW type{};
    type.lpfnWndProc = procedure;
    type.hInstance = instance;
    type.hCursor = LoadCursorW(nullptr, reinterpret_cast<LPCWSTR>(IDC_ARROW));
    type.hbrBackground = static_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
    type.lpszClassName = L"StarfallHud";
    if (!RegisterClassW(&type)) return 1;
    g_window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, type.lpszClassName, L"Starfall", WS_POPUP | WS_CLIPCHILDREN, 0, 0,
                               560, 220, nullptr, nullptr, instance, nullptr);
    if (!g_window) return 1;
    const MARGINS margins = {-1, -1, -1, -1};
    DwmExtendFrameIntoClientArea(g_window, &margins);
    const DWORD corners = 1;
    DwmSetWindowAttribute(g_window, 33, &corners, sizeof(corners));
    const DWORD border = 0xFFFFFFFE;
    DwmSetWindowAttribute(g_window, 34, &border, sizeof(border));
    dock();
    ShowWindow(g_window, SW_HIDE);
    start_webview();
    const HHOOK hook = SetWindowsHookExW(WH_KEYBOARD_LL, keyboard, instance, 0);
    MSG message;
    while (GetMessageW(&message, nullptr, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    if (hook) UnhookWindowsHookEx(hook);
    reset_bridge();
    join_workers();
    if (g_view) g_view->Release();
    if (g_controller) g_controller->Release();
    gdiplus.shutdown();
    CoUninitialize();
    return 0;
}
