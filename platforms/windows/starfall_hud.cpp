#include <windows.h>
#include <objbase.h>
#include <dwmapi.h>
#include <uiautomation.h>
#include <functional>
#include <string>
#include <utility>
#include <vector>
#include "WebView2.h"
#include "overlay_core.h"
#include "win_util.h"

namespace {

using sfo::Json;

constexpr char kOrigin[] = "http://127.0.0.1:4317";
constexpr wchar_t kHome[] = L"http://127.0.0.1:4317/";
constexpr wchar_t kFallback[] =
    L"<!doctype html><meta charset=utf-8><body style='font:14px Segoe UI;background:#1b1838;color:#fff;padding:20px'>"
    L"<p>Starfall is not reachable on 127.0.0.1:4317.</p><p><a style='color:#7b86eb' href='http://127.0.0.1:4317/'>Retry</a></p>";
constexpr wchar_t kDragScript[] =
    L"addEventListener('mousedown',e=>{if(e.button===0&&e.target.closest('.hud-bar')&&!e.target.closest('input,select,button,a'))"
    L"chrome.webview.postMessage({id:0,method:'window.drag'})});";

constexpr IID kEnvironmentCompleted = {0x4e8a3389, 0xc9d8, 0x4bd2, {0xb6, 0xb5, 0x12, 0x4f, 0xee, 0x6c, 0xc1, 0x4d}};
constexpr IID kControllerCompleted = {0x6c4819f3, 0xc9b7, 0x4260, {0x81, 0x27, 0xc9, 0xf5, 0xbd, 0xe7, 0xf6, 0x8c}};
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

HWND g_window = nullptr;
bool g_chord_latched = false;
ICoreWebView2Controller* g_controller = nullptr;
ICoreWebView2* g_view = nullptr;
const wchar_t* g_notice = L"Loading Starfall\x2026";
bool g_falling_back = false;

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
    for (auto& in : inputs) in.type = INPUT_MOUSE;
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

void yield_focus() {
    if (GetForegroundWindow() != g_window) return;
    ShowWindow(g_window, SW_MINIMIZE);
    Sleep(120);
}

void restore() {
    if (IsIconic(g_window)) ShowWindow(g_window, SW_SHOWNOACTIVATE);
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
        ShowWindow(g_window, SW_MINIMIZE);
        ok = true;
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

void attach(ICoreWebView2Controller* controller) {
    g_controller = controller;
    g_controller->AddRef();
    if (FAILED(g_controller->get_CoreWebView2(&g_view)) || !g_view) {
        notice(L"WebView2 failed to start.");
        return;
    }
    EventRegistrationToken token{};
    g_view->AddScriptToExecuteOnDocumentCreated(kDragScript, nullptr);
    g_view->add_WebMessageReceived(
        Callback<ICoreWebView2WebMessageReceivedEventHandler, ICoreWebView2*, ICoreWebView2WebMessageReceivedEventArgs*>(
            kMessageReceived,
            [](ICoreWebView2*, ICoreWebView2WebMessageReceivedEventArgs* args) {
                LPWSTR source = nullptr, json = nullptr;
                if (FAILED(args->get_Source(&source)) || !sfo::same_origin(take(source), kOrigin)) return S_OK;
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
                if (!fallback && !sfo::same_origin(url, kOrigin)) args->put_Cancel(TRUE);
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
                    g_falling_back = false;
                    return S_OK;
                }
                g_falling_back = true;
                view->NavigateToString(kFallback);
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
    g_view->Navigate(kHome);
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
        const bool shift = key.vkCode == VK_LSHIFT || key.vkCode == VK_RSHIFT;
        if (shift && !(key.flags & LLKHF_INJECTED) && (wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN)) {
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
            if (g_controller) g_controller->Close();
            PostQuitMessage(0);
            return 0;
        default:
            return DefWindowProcW(window, message, wparam, lparam);
    }
}

}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR, int show) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return 1;
    WNDCLASSW type{};
    type.lpfnWndProc = procedure;
    type.hInstance = instance;
    type.hCursor = LoadCursorW(nullptr, reinterpret_cast<LPCWSTR>(IDC_ARROW));
    type.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
    type.lpszClassName = L"StarfallHud";
    if (!RegisterClassW(&type)) return 1;
    g_window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_APPWINDOW, type.lpszClassName, L"Starfall", WS_POPUP | WS_CLIPCHILDREN, 0, 0,
                               560, 220, nullptr, nullptr, instance, nullptr);
    if (!g_window) return 1;
    const DWORD corners = 2;
    DwmSetWindowAttribute(g_window, 33, &corners, sizeof(corners));
    dock();
    ShowWindow(g_window, show);
    start_webview();
    const HHOOK hook = SetWindowsHookExW(WH_KEYBOARD_LL, keyboard, instance, 0);
    MSG message;
    while (GetMessageW(&message, nullptr, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    if (hook) UnhookWindowsHookEx(hook);
    if (g_view) g_view->Release();
    if (g_controller) g_controller->Release();
    CoUninitialize();
    return 0;
}
