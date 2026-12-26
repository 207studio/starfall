#include <windows.h>
#include <mmdeviceapi.h>
#include <shellapi.h>
#include <objidl.h>
#include <fcntl.h>
#include <io.h>
#include <algorithm>
#include <cstdio>
#include <iostream>
namespace Gdiplus {
using std::max;
using std::min;
}
#include <gdiplus.h>

#include "os_bridge_core.h"
#include "win_util.h"

namespace {

constexpr std::size_t kMaxNodes = 120;
constexpr UINT kMessageTimeoutMs = 200;

struct Reply {
    bool ok = true;
    std::string json;
};

Reply outcome(sfb::Op op, bool ok, const std::string& detail) { return {ok, sfb::outcome_json(ok, sfb::rung_of(op), detail)}; }

bool desktop_available() {
    const HDESK desktop = OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
    if (!desktop) return false;
    CloseDesktop(desktop);
    return true;
}

bool elevated() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return false;
    TOKEN_ELEVATION value{};
    DWORD size = 0;
    const bool ok = GetTokenInformation(token, TokenElevation, &value, sizeof(value), &size) && value.TokenIsElevated;
    CloseHandle(token);
    return ok;
}

bool has_endpoint(IMMDeviceEnumerator* enumerator, EDataFlow flow) {
    IMMDevice* device = nullptr;
    if (FAILED(enumerator->GetDefaultAudioEndpoint(flow, eConsole, &device)) || !device) return false;
    device->Release();
    return true;
}

std::string audio_caps() {
    bool mic = false, loopback = false;
    const HRESULT init = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    IMMDeviceEnumerator* enumerator = nullptr;
    if (SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, __uuidof(IMMDeviceEnumerator),
                                   reinterpret_cast<void**>(&enumerator)))) {
        mic = has_endpoint(enumerator, eCapture);
        loopback = has_endpoint(enumerator, eRender);
        enumerator->Release();
    }
    if (SUCCEEDED(init)) CoUninitialize();
    return sfb::audio_json(mic, loopback);
}

sfb::Bounds bounds_of(HWND window) {
    RECT r{};
    if (!GetWindowRect(window, &r)) return {};
    return {r.left, r.top, static_cast<std::uint32_t>(std::max<LONG>(r.right - r.left, 0)),
            static_cast<std::uint32_t>(std::max<LONG>(r.bottom - r.top, 0))};
}

std::string handle_id(HWND window) {
    return "hwnd:" + std::to_string(reinterpret_cast<std::uintptr_t>(window));
}

std::string caption(HWND window) {
    wchar_t text[512] = {};
    GetWindowTextW(window, text, 512);
    return sfw::narrow(text);
}

std::string control_text(HWND window) {
    wchar_t text[501] = {};
    DWORD_PTR copied = 0;
    if (!SendMessageTimeoutW(window, WM_GETTEXT, 501, reinterpret_cast<LPARAM>(text), SMTO_ABORTIFHUNG, kMessageTimeoutMs, &copied))
        return std::string();
    text[500] = L'\0';
    return sfw::narrow(text);
}

bool masks_input(HWND window) {
    DWORD_PTR mask = 0;
    if (!SendMessageTimeoutW(window, EM_GETPASSWORDCHAR, 0, 0, SMTO_ABORTIFHUNG, kMessageTimeoutMs, &mask)) return true;
    return mask != 0;
}

std::string process_name(DWORD pid) {
    const HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!process) return std::string();
    wchar_t path[1024] = {};
    DWORD size = 1024;
    std::string name;
    if (QueryFullProcessImageNameW(process, 0, path, &size)) {
        name = sfw::narrow(path);
        name = name.substr(name.find_last_of('\\') + 1);
        if (name.size() > 4 && sfb::lower(name.substr(name.size() - 4)) == ".exe") name.resize(name.size() - 4);
    }
    CloseHandle(process);
    return name;
}

struct Walk {
    HWND root;
    HWND focus;
    sfb::Snapshot* snapshot;
};

BOOL CALLBACK visit(HWND window, LPARAM param) {
    Walk& walk = *reinterpret_cast<Walk*>(param);
    if (walk.snapshot->nodes.size() >= kMaxNodes) return FALSE;
    if (!IsWindowVisible(window)) return TRUE;
    wchar_t class_name[256] = {};
    GetClassNameW(window, class_name, 256);
    const sfb::Control control = sfb::classify(sfw::narrow(class_name), static_cast<std::uint32_t>(GetWindowLongW(window, GWL_STYLE)));
    sfb::Node node;
    node.id = handle_id(window);
    node.role = control.role;
    node.bounds = bounds_of(window);
    node.enabled = IsWindowEnabled(window) != 0;
    node.focused = window == walk.focus;
    node.secure = control.secure || (control.editable && masks_input(window));
    if (!control.editable) {
        node.title = caption(window);
    } else if (!node.secure) {
        node.value = control_text(window);
        node.has_value = true;
    }
    for (HWND parent = GetAncestor(window, GA_PARENT); parent && parent != walk.root; parent = GetAncestor(parent, GA_PARENT)) {
        if (node.parent_id.empty() && IsWindowVisible(parent)) node.parent_id = handle_id(parent);
        ++node.depth;
    }
    ++node.depth;
    if (node.parent_id.empty()) node.parent_id = handle_id(walk.root);
    if (node.role != "unknown" || !node.title.empty()) walk.snapshot->nodes.push_back(std::move(node));
    return TRUE;
}

std::int64_t unix_ms() {
    FILETIME now{};
    GetSystemTimeAsFileTime(&now);
    const std::uint64_t ticks = (static_cast<std::uint64_t>(now.dwHighDateTime) << 32) | now.dwLowDateTime;
    return static_cast<std::int64_t>(ticks / 10000 - 11644473600000ull);
}

Reply observe() {
    const HWND window = GetForegroundWindow();
    if (!window) return {false, sfb::failure_json("target_not_found", "no foreground window")};
    DWORD pid = 0;
    const DWORD thread = GetWindowThreadProcessId(window, &pid);
    GUITHREADINFO info{};
    info.cbSize = sizeof(info);
    GetGUIThreadInfo(thread, &info);
    sfb::Snapshot snapshot;
    snapshot.timestamp_ms = unix_ms();
    snapshot.app_pid = pid;
    snapshot.app_name = process_name(pid);
    snapshot.window_title = caption(window);
    snapshot.window = bounds_of(window);
    snapshot.display = {static_cast<std::uint32_t>(GetSystemMetrics(SM_CXSCREEN)),
                        static_cast<std::uint32_t>(GetSystemMetrics(SM_CYSCREEN))};
    sfb::Node root;
    root.id = handle_id(window);
    root.role = "window";
    root.title = snapshot.window_title;
    root.bounds = snapshot.window;
    root.enabled = IsWindowEnabled(window) != 0;
    root.focused = window == info.hwndFocus;
    snapshot.nodes.push_back(root);
    Walk walk{window, info.hwndFocus, &snapshot};
    EnumChildWindows(window, visit, reinterpret_cast<LPARAM>(&walk));
    return {true, sfb::snapshot_json(snapshot)};
}

Reply cursor_pos() {
    POINT at{};
    if (!GetCursorPos(&at)) return {false, sfb::failure_json("failed", "cursor position unavailable")};
    return {true, sfb::cursor_json({at.x, at.y})};
}

Reply element_at(const sfb::Request& r) {
    POINT point{r.point.x, r.point.y};
    if (!r.has_point && !GetCursorPos(&point)) return {false, sfb::failure_json("failed", "cursor position unavailable")};
    const HWND window = WindowFromPoint(point);
    if (!window) return {false, sfb::failure_json("target_not_found", "no window at point")};
    DWORD pid = 0;
    GetWindowThreadProcessId(window, &pid);
    wchar_t class_name[256] = {};
    GetClassNameW(window, class_name, 256);
    const sfb::Control control = sfb::classify(sfw::narrow(class_name), static_cast<std::uint32_t>(GetWindowLongW(window, GWL_STYLE)));
    const HWND root = GetAncestor(window, GA_ROOT);
    sfb::Element element;
    element.app_name = process_name(pid);
    element.role = control.role;
    element.bounds = bounds_of(window);
    element.secure = control.secure || (control.editable && masks_input(window));
    if (root && !(element.secure && root == window)) element.window_title = caption(root);
    if (!element.secure) {
        if (control.editable) element.value = control_text(window);
        else element.title = caption(window);
    }
    return {true, sfb::element_json(element)};
}

std::vector<unsigned char> encode_jpeg(int width, int height, void* pixels) {
    static const CLSID jpeg = {0x557CF401, 0x1A04, 0x11D3, {0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x1E}};
    std::vector<unsigned char> out;
    Gdiplus::GdiplusStartupInput startup;
    ULONG_PTR token = 0;
    if (Gdiplus::GdiplusStartup(&token, &startup, nullptr) != Gdiplus::Ok) return out;
    IStream* stream = nullptr;
    if (SUCCEEDED(CreateStreamOnHGlobal(nullptr, TRUE, &stream))) {
        Gdiplus::Bitmap image(width, height, width * 4, PixelFormat32bppRGB, static_cast<BYTE*>(pixels));
        ULONG quality = 70;
        Gdiplus::EncoderParameters parameters{};
        parameters.Count = 1;
        parameters.Parameter[0].Guid = Gdiplus::EncoderQuality;
        parameters.Parameter[0].Type = Gdiplus::EncoderParameterValueTypeLong;
        parameters.Parameter[0].NumberOfValues = 1;
        parameters.Parameter[0].Value = &quality;
        STATSTG stat{};
        HGLOBAL memory = nullptr;
        if (image.Save(stream, &jpeg, &parameters) == Gdiplus::Ok && SUCCEEDED(stream->Stat(&stat, STATFLAG_NONAME)) &&
            SUCCEEDED(GetHGlobalFromStream(stream, &memory))) {
            const auto* bytes = static_cast<const unsigned char*>(GlobalLock(memory));
            if (bytes) {
                out.assign(bytes, bytes + stat.cbSize.QuadPart);
                GlobalUnlock(memory);
            }
        }
        stream->Release();
    }
    Gdiplus::GdiplusShutdown(token);
    return out;
}

Reply capture() {
    const int screen_width = GetSystemMetrics(SM_CXSCREEN), screen_height = GetSystemMetrics(SM_CYSCREEN);
    const Reply failed{false, sfb::failure_json("failed", "screen capture failed")};
    if (screen_width <= 0 || screen_height <= 0) return failed;
    const int width = std::min(screen_width, 1920);
    const int height = std::max(1, screen_height * width / screen_width);
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(info.bmiHeader);
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    const HDC screen = GetDC(nullptr);
    const HDC memory = CreateCompatibleDC(screen);
    void* pixels = nullptr;
    const HBITMAP bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &pixels, nullptr, 0);
    std::vector<unsigned char> jpeg;
    if (memory && bitmap && pixels) {
        const HGDIOBJ previous = SelectObject(memory, bitmap);
        SetStretchBltMode(memory, HALFTONE);
        SetBrushOrgEx(memory, 0, 0, nullptr);
        if (StretchBlt(memory, 0, 0, width, height, screen, 0, 0, screen_width, screen_height, SRCCOPY | CAPTUREBLT)) {
            GdiFlush();
            jpeg = encode_jpeg(width, height, pixels);
        }
        SelectObject(memory, previous);
    }
    if (bitmap) DeleteObject(bitmap);
    if (memory) DeleteDC(memory);
    ReleaseDC(nullptr, screen);
    if (jpeg.empty()) return failed;
    return {true, sfb::frame_json(static_cast<std::uint32_t>(width), static_cast<std::uint32_t>(height),
                                  static_cast<double>(width) / screen_width, jpeg)};
}

bool send(std::vector<INPUT>& inputs) {
    return inputs.empty() || SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT)) == inputs.size();
}

INPUT mouse_input(DWORD flags, DWORD data = 0) {
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flags;
    in.mi.mouseData = data;
    return in;
}

bool on_screen(sfb::Point p) {
    const int x = GetSystemMetrics(SM_XVIRTUALSCREEN), y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    return p.x >= x && p.y >= y && p.x < x + GetSystemMetrics(SM_CXVIRTUALSCREEN) && p.y < y + GetSystemMetrics(SM_CYVIRTUALSCREEN);
}

INPUT move_input(sfb::Point p) {
    INPUT in = mouse_input(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK);
    in.mi.dx = sfo::absolute_coordinate(p.x, GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN));
    in.mi.dy = sfo::absolute_coordinate(p.y, GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    return in;
}

Reply pointer(const sfb::Request& r) {
    const bool drag = r.op == sfb::Op::Drag;
    if (drag ? !on_screen(r.from) || !on_screen(r.to) : r.has_point && !on_screen(r.point))
        return outcome(r.op, false, "point is outside the desktop");
    std::vector<INPUT> inputs;
    if (r.has_point) inputs.push_back(move_input(r.point));
    bool ok = true;
    if (r.op == sfb::Op::Click) {
        static const DWORD downs[] = {MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_MIDDLEDOWN};
        static const DWORD ups[] = {MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_MIDDLEUP};
        int button = static_cast<int>(r.button);
        if (GetSystemMetrics(SM_SWAPBUTTON) && button < 2) button = 1 - button;
        for (std::uint32_t i = 0; i < r.clicks; ++i) {
            inputs.push_back(mouse_input(downs[button]));
            inputs.push_back(mouse_input(ups[button]));
        }
        ok = send(inputs);
    } else if (r.op == sfb::Op::Scroll) {
        ok = send(inputs);
        const int steps = std::max(1, (std::max(std::abs(r.dx), std::abs(r.dy)) + 999) / 1000);
        const auto part = [steps](std::int32_t total, int step) {
            const long long whole = static_cast<long long>(total) * WHEEL_DELTA / 100;
            return static_cast<DWORD>(whole * (step + 1) / steps - whole * step / steps);
        };
        for (int step = 0; ok && step < steps; ++step) {
            inputs.clear();
            if (r.dy) inputs.push_back(mouse_input(MOUSEEVENTF_WHEEL, part(r.dy, step)));
            if (r.dx) inputs.push_back(mouse_input(MOUSEEVENTF_HWHEEL, part(-r.dx, step)));
            ok = send(inputs);
        }
    } else if (drag) {
        const bool swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        inputs = {move_input(r.from), mouse_input(swapped ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_LEFTDOWN)};
        ok = send(inputs);
        constexpr int steps = 16;
        for (int i = 1; ok && i <= steps; ++i) {
            Sleep(10);
            const auto at = [i, steps](std::int32_t a, std::int32_t b) {
                return static_cast<std::int32_t>(a + (static_cast<long long>(b) - a) * i / steps);
            };
            inputs = {move_input({at(r.from.x, r.to.x), at(r.from.y, r.to.y)})};
            ok = send(inputs);
        }
        Sleep(30);
        inputs = {mouse_input(swapped ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_LEFTUP)};
        ok = send(inputs) && ok;
    } else {
        ok = send(inputs);
    }
    return outcome(r.op, ok, ok ? "sent" : "SendInput was blocked");
}

INPUT key_input(WORD vk, WORD scan, DWORD flags) {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = scan;
    in.ki.dwFlags = flags;
    return in;
}

bool tap_combo(const sfb::Stroke& stroke) {
    const auto event = [](const sfb::Key& key, DWORD flags) {
        return key_input(key.vk, 0, flags | (key.extended ? KEYEVENTF_EXTENDEDKEY : 0));
    };
    std::vector<INPUT> inputs, release;
    for (const auto& key : stroke.modifiers) inputs.push_back(event(key, 0));
    for (const auto& key : stroke.keys) {
        inputs.push_back(event(key, 0));
        inputs.push_back(event(key, KEYEVENTF_KEYUP));
    }
    for (auto key = stroke.modifiers.rbegin(); key != stroke.modifiers.rend(); ++key) inputs.push_back(event(*key, KEYEVENTF_KEYUP));
    if (send(inputs)) return true;
    for (const auto& key : stroke.keys) release.push_back(event(key, KEYEVENTF_KEYUP));
    for (const auto& key : stroke.modifiers) release.push_back(event(key, KEYEVENTF_KEYUP));
    send(release);
    return false;
}

bool type_units(const std::wstring& text) {
    std::vector<INPUT> inputs;
    for (const wchar_t unit : text) {
        if (unit == L'\r') continue;
        const WORD vk = unit == L'\n' ? VK_RETURN : unit == L'\t' ? VK_TAB : 0;
        const WORD scan = vk ? 0 : static_cast<WORD>(unit);
        const DWORD flags = vk ? 0 : KEYEVENTF_UNICODE;
        inputs.push_back(key_input(vk, scan, flags));
        inputs.push_back(key_input(vk, scan, flags | KEYEVENTF_KEYUP));
        if (inputs.size() >= 64) {
            if (!send(inputs)) return false;
            inputs.clear();
            Sleep(2);
        }
    }
    return send(inputs);
}

Reply type_text(const sfb::Request& r) {
    const std::wstring text = sfw::widen(r.text);
    if (text.size() > 20000) return outcome(r.op, false, "invalid arguments: text exceeds 20000 characters");
    bool ok = type_units(text);
    if (ok && r.submit) ok = tap_combo({{}, {sfb::Key{VK_RETURN, false, false}}});
    return outcome(r.op, ok, ok ? "typed" : "SendInput was blocked");
}

bool open_clipboard(HWND owner) {
    for (int attempt = 0; attempt < 20; ++attempt) {
        if (OpenClipboard(owner)) return true;
        Sleep(10);
    }
    return false;
}

bool put_text(const std::wstring& text) {
    const std::size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    const HGLOBAL memory = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!memory) return false;
    void* target = GlobalLock(memory);
    if (target) {
        std::memcpy(target, text.c_str(), bytes);
        GlobalUnlock(memory);
        if (SetClipboardData(CF_UNICODETEXT, memory)) return true;
    }
    GlobalFree(memory);
    return false;
}

Reply paste(const sfb::Request& r) {
    const HWND owner = CreateWindowExW(0, L"STATIC", L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, nullptr, nullptr);
    const auto finish = [&](bool ok, const char* detail) {
        if (owner) DestroyWindow(owner);
        return outcome(r.op, ok, detail);
    };
    if (!owner || !open_clipboard(owner)) return finish(false, "clipboard unavailable");
    const bool had_text = IsClipboardFormatAvailable(CF_UNICODETEXT) != 0;
    if (!had_text && CountClipboardFormats() > 0) {
        CloseClipboard();
        return finish(false, "clipboard holds non-text content; not overwritten");
    }
    std::wstring saved;
    if (had_text) {
        const HANDLE data = GetClipboardData(CF_UNICODETEXT);
        const auto* source = data ? static_cast<const wchar_t*>(GlobalLock(data)) : nullptr;
        if (!source) {
            CloseClipboard();
            return finish(false, "clipboard could not be saved");
        }
        const std::size_t limit = GlobalSize(data) / sizeof(wchar_t);
        std::size_t length = 0;
        while (length < limit && source[length]) ++length;
        saved.assign(source, length);
        GlobalUnlock(data);
    }
    const bool set = EmptyClipboard() && put_text(sfw::widen(r.text));
    CloseClipboard();
    const DWORD sequence = GetClipboardSequenceNumber();
    const bool sent = set && tap_combo({{sfb::Key{VK_CONTROL, false, true}}, {sfb::Key{'V', false, false}}});
    if (sent) Sleep(300);
    bool restored = true;
    if (!set || GetClipboardSequenceNumber() == sequence) {
        restored = open_clipboard(owner);
        if (restored) {
            restored = EmptyClipboard() && (!had_text || put_text(saved));
            CloseClipboard();
        }
    }
    if (!sent) return finish(false, set ? "SendInput was blocked" : "clipboard write failed");
    return finish(true, restored ? "pasted" : "pasted; previous clipboard not restored");
}

Reply key_combo(const sfb::Request& r) {
    sfb::Stroke stroke;
    if (!sfb::map_combo(r.keys, stroke)) return outcome(r.op, false, "invalid arguments: keys must be a non-empty list of known key names");
    const bool ok = tap_combo(stroke);
    return outcome(r.op, ok, ok ? "sent" : "SendInput was blocked");
}

std::wstring find_shortcut(const std::wstring& folder, const std::wstring& file, int depth) {
    WIN32_FIND_DATAW found{};
    const HANDLE search = FindFirstFileW((folder + L"\\*").c_str(), &found);
    if (search == INVALID_HANDLE_VALUE) return std::wstring();
    std::wstring match;
    do {
        const std::wstring name = found.cFileName;
        if (name == L"." || name == L"..") continue;
        if (found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
            if (depth < 4 && !(found.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT))
                match = find_shortcut(folder + L"\\" + name, file, depth + 1);
        } else if (CompareStringOrdinal(name.c_str(), -1, file.c_str(), -1, TRUE) == CSTR_EQUAL) {
            match = folder + L"\\" + name;
        }
    } while (match.empty() && FindNextFileW(search, &found));
    FindClose(search);
    return match;
}

std::wstring start_menu_shortcut(const std::wstring& app) {
    for (const wchar_t* variable : {L"APPDATA", L"ProgramData"}) {
        wchar_t base[MAX_PATH] = {};
        const DWORD n = GetEnvironmentVariableW(variable, base, MAX_PATH);
        if (!n || n >= MAX_PATH) continue;
        const std::wstring match = find_shortcut(std::wstring(base) + L"\\Microsoft\\Windows\\Start Menu\\Programs", app + L".lnk", 0);
        if (!match.empty()) return match;
    }
    return std::wstring();
}

bool shell_open(const std::wstring& target) {
    wchar_t system[MAX_PATH] = {};
    if (!GetSystemDirectoryW(system, MAX_PATH) || !SetCurrentDirectoryW(system)) return false;
    const HRESULT init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    SHELLEXECUTEINFOW info{};
    info.cbSize = sizeof(info);
    info.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    info.lpVerb = L"open";
    info.lpFile = target.c_str();
    info.nShow = SW_SHOWNORMAL;
    const bool ok = ShellExecuteExW(&info) != 0;
    if (SUCCEEDED(init)) CoUninitialize();
    return ok;
}

Reply open_app(const sfb::Request& r) {
    if (!sfb::safe_app_name(r.app_name)) return outcome(r.op, false, "blocked: not an application name");
    const std::wstring name = sfw::widen(r.app_name);
    const std::wstring shortcut = start_menu_shortcut(name);
    const bool ok = shell_open(shortcut.empty() ? name : shortcut);
    return outcome(r.op, ok, (ok ? "opened " : "application not found: ") + r.app_name);
}

Reply open_url(const sfb::Request& r) {
    if (!sfb::safe_url(r.url)) return outcome(r.op, false, "blocked: only http and https URLs are allowed");
    const bool ok = shell_open(sfw::widen(r.url));
    return outcome(r.op, ok, ok ? "opened " + r.url : "no handler opened the URL");
}

Reply run(const sfb::Request& r) {
    switch (r.op) {
    case sfb::Op::Permissions: return {true, sfb::permissions_json(desktop_available(), elevated())};
    case sfb::Op::AudioCaps: return {true, audio_caps()};
    case sfb::Op::CursorPos: return cursor_pos();
    case sfb::Op::ElementAt: return element_at(r);
    case sfb::Op::Quit: return {true, sfb::quit_json()};
    case sfb::Op::Observe: return observe();
    case sfb::Op::Capture: return capture();
    case sfb::Op::Click:
    case sfb::Op::MoveCursor:
    case sfb::Op::Drag:
    case sfb::Op::Scroll: return pointer(r);
    case sfb::Op::TypeText: return type_text(r);
    case sfb::Op::Paste: return paste(r);
    case sfb::Op::KeyCombo: return key_combo(r);
    case sfb::Op::OpenApp: return open_app(r);
    case sfb::Op::OpenUrl: return open_url(r);
    case sfb::Op::AxAction:
    case sfb::Op::AxSetValue: break;
    }
    return {false, sfb::failure_json("unsupported", "accessibility actions are not available on Windows; use pointer or keyboard input")};
}

int self_test() {
    int failures = 0;
    const auto check = [&](bool condition, const char* what) {
        if (!condition) {
            ++failures;
            std::fprintf(stderr, "self-test failed: %s\n", what);
        }
    };
    sfb::Request request;
    std::string error;
    check(sfb::parse_request(R"({"op":"click","args":{"x":1,"y":2}})", request, error) && request.point.y == 2, "parser");
    check(!sfb::parse_request(R"({"op":"nope"})", request, error), "unknown op");
    check(sfb::safe_url("https://example.com"), "https url");
    for (const char* bad : {"file:///C:/x", "javascript:alert(1)"}) check(!sfb::safe_url(bad), bad);
    sfb::Key key;
    check(sfb::map_key("enter", key) && key.vk == VK_RETURN, "key mapper");
    sfo::Json parsed;
    check(sfo::JsonParser::parse(sfb::permissions_json(desktop_available(), elevated()), parsed) && parsed.get("accessibility"),
          "permissions");
    check(sfo::JsonParser::parse(audio_caps(), parsed) && parsed.get("mic_available") && parsed.get("loopback_available"),
          "audio_caps");
    if (!failures) std::puts("self-test: ok");
    return failures ? 1 : 0;
}

std::string read_stdin() {
    std::string input;
    char buffer[4096];
    while (input.size() <= sfb::kMaxRequest && (std::cin.read(buffer, sizeof(buffer)) || std::cin.gcount()))
        input.append(buffer, static_cast<std::size_t>(std::cin.gcount()));
    return input;
}

bool read_line(std::string& line, bool& oversized) {
    line.clear();
    oversized = false;
    std::streambuf* in = std::cin.rdbuf();
    for (int c = in->sbumpc(); c != std::char_traits<char>::eof(); c = in->sbumpc()) {
        if (c == '\n') return true;
        if (line.size() < sfb::kMaxRequest) line.push_back(static_cast<char>(c));
        else oversized = true;
    }
    return !line.empty();
}

int daemon() {
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    std::string line;
    bool oversized = false;
    while (read_line(line, oversized)) {
        if (!oversized && line.find_first_not_of(" \t\r") == std::string::npos) continue;
        sfb::Request request;
        std::string error, op, json;
        bool quit = false;
        if (oversized) {
            json = sfb::rejection_json(op, "request is too large");
        } else if (!sfb::parse_request(line, request, error, &op)) {
            json = sfb::rejection_json(op, error);
        } else {
            json = run(request).json;
            quit = request.op == sfb::Op::Quit;
        }
        std::printf("%s\n", json.c_str());
        if (std::fflush(stdout) != 0) return 1;
        if (quit) break;
    }
    return 0;
}

std::vector<std::string> arguments() {
    std::vector<std::string> out;
    int count = 0;
    wchar_t** wide = CommandLineToArgvW(GetCommandLineW(), &count);
    for (int i = 1; wide && i < count; ++i) out.push_back(sfw::narrow(wide[i]));
    if (wide) LocalFree(wide);
    return out;
}

bool parse_arguments(const std::vector<std::string>& args, sfb::Request& out, std::string& error, std::string& op) {
    error = "usage: starfall-os-windows --self-test | --daemon | --rpc [json] | <op> [args-json]";
    if (args.empty() || args.size() > 2) return false;
    if (args[0] == "--rpc") return sfb::parse_request(args.size() == 2 ? args[1] : read_stdin(), out, error, &op);
    op = args[0];
    for (char& c : op)
        if (c == '-') c = '_';
    sfo::Json json;
    json.type = sfo::Json::Object;
    if (args.size() == 2) {
        if (op == "open_app" || op == "open_url") {
            sfo::Json value;
            value.type = sfo::Json::String;
            value.text = args[1];
            json.fields.emplace_back(op == "open_app" ? "app_name" : "url", value);
        } else if (!sfo::JsonParser::parse(args[1], json)) {
            error = "args are not valid JSON";
            return false;
        }
    }
    return sfb::build_request(op, json, out, error);
}

}

int main() {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    const std::vector<std::string> args = arguments();
    if (args.size() == 1 && args[0] == "--self-test") return self_test();
    if (args.size() == 1 && args[0] == "--daemon") return daemon();
    sfb::Request request;
    std::string error, op;
    if (!parse_arguments(args, request, error, op)) {
        std::printf("%s\n", sfb::rejection_json(op, error).c_str());
        return 1;
    }
    const Reply reply = run(request);
    std::printf("%s\n", reply.json.c_str());
    return reply.ok ? 0 : 1;
}
