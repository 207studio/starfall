#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <shellapi.h>
#include <objidl.h>
#include <uiautomation.h>
#include <fcntl.h>
#include <io.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <cstdio>
#include <cwchar>
#include <deque>
#include <iostream>
#include <memory>
#include <mutex>
#include <optional>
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

#include "os_bridge_core.h"
#include "win_util.h"

namespace {

constexpr std::size_t kMaxNodes = 200;
constexpr std::size_t kMaxVisited = 3000;
constexpr ULONGLONG kWalkMs = 4000;
constexpr DWORD kProviderTimeoutMs = 2000;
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

std::wstring stt_program() {
    const DWORD size = GetEnvironmentVariableW(L"STARFALL_STT_CMD", nullptr, 0);
    if (!size) return {};
    std::wstring path(size, L'\0');
    const DWORD length = GetEnvironmentVariableW(L"STARFALL_STT_CMD", path.data(), size);
    if (!length || length >= size) return {};
    path.resize(length);
    const DWORD attrs = GetFileAttributesW(path.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES || (attrs & FILE_ATTRIBUTE_DIRECTORY)) return {};
    return path;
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
    return sfb::audio_json(mic, loopback, !stt_program().empty());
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

std::uint64_t window_id(HWND window) { return reinterpret_cast<std::uintptr_t>(window); }

template <class T>
class Held {
public:
    Held() = default;
    Held(Held&& other) noexcept : at(other.at) { other.at = nullptr; }
    Held& operator=(Held&& other) noexcept {
        std::swap(at, other.at);
        return *this;
    }
    ~Held() {
        if (at) at->Release();
    }
    T** put() { return &at; }
    void** raw() { return reinterpret_cast<void**>(&at); }
    T* get() const { return at; }
    T* operator->() const { return at; }
    explicit operator bool() const { return at != nullptr; }

private:
    T* at = nullptr;
};
using Element = Held<IUIAutomationElement>;

struct Apartment {
    const HRESULT entered = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    Apartment() = default;
    Apartment(const Apartment&) = delete;
    Apartment& operator=(const Apartment&) = delete;
    ~Apartment() {
        if (SUCCEEDED(entered)) CoUninitialize();
    }
};

struct Automation {
    Apartment apartment;
    Held<IUIAutomation> client;
    Held<IUIAutomationCacheRequest> cache;
    Held<IUIAutomationTreeWalker> walker;
    bool ready = false;

    Automation() {
        if (FAILED(CoCreateInstance(__uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER, __uuidof(IUIAutomation), client.raw())) &&
            FAILED(CoCreateInstance(__uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER, __uuidof(IUIAutomation), client.raw())))
            return;
        Held<IUIAutomation2> limits;
        if (SUCCEEDED(client->QueryInterface(__uuidof(IUIAutomation2), limits.raw())) && limits) {
            limits->put_ConnectionTimeout(kProviderTimeoutMs);
            limits->put_TransactionTimeout(kProviderTimeoutMs);
        }
        if (FAILED(client->CreateCacheRequest(cache.put())) || FAILED(client->get_ControlViewWalker(walker.put()))) return;
        for (const PROPERTYID property :
             {UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsEnabledPropertyId,
              UIA_HasKeyboardFocusPropertyId, UIA_IsPasswordPropertyId, UIA_ClassNamePropertyId, UIA_IsValuePatternAvailablePropertyId})
            if (FAILED(cache->AddProperty(property))) return;
        ready = true;
    }
};

std::string take(BSTR text) {
    const std::string out = text ? sfw::narrow(std::wstring(text, std::min<UINT>(SysStringLen(text), 500)).c_str()) : std::string();
    SysFreeString(text);
    return out;
}

template <class Pattern>
Held<Pattern> pattern_of(IUIAutomationElement* element, PATTERNID id) {
    Held<Pattern> pattern;
    if (FAILED(element->GetCurrentPatternAs(id, __uuidof(Pattern), pattern.raw()))) return Held<Pattern>();
    return pattern;
}

std::string runtime_id(IUIAutomationElement* element) {
    SAFEARRAY* parts = nullptr;
    std::string out;
    if (FAILED(element->GetRuntimeId(&parts)) || !parts) return out;
    LONG first = 0, last = -1;
    if (SUCCEEDED(SafeArrayGetLBound(parts, 1, &first)) && SUCCEEDED(SafeArrayGetUBound(parts, 1, &last)))
        for (LONG i = first; i <= last; ++i) {
            int part = 0;
            if (FAILED(SafeArrayGetElement(parts, &i, &part))) break;
            out += (out.empty() ? "" : ".") + std::to_string(part);
        }
    SafeArrayDestroy(parts);
    return out;
}

bool cached_password(IUIAutomationElement* element) {
    BOOL password = TRUE;
    return FAILED(element->get_CachedIsPassword(&password)) || password;
}

bool inside_password(const Automation& ui, IUIAutomationElement* element) {
    if (cached_password(element)) return true;
    Element current;
    for (int level = 0; level < 6; ++level) {
        Element parent;
        if (FAILED(ui.walker->GetParentElementBuildCache(current ? current.get() : element, ui.cache.get(), parent.put())) || !parent)
            return false;
        if (cached_password(parent.get())) return true;
        current = std::move(parent);
    }
    return false;
}

bool read_node(IUIAutomationElement* element, bool secure, sfb::Node& node) {
    CONTROLTYPEID type = 0;
    if (FAILED(element->get_CachedControlType(&type))) return false;
    BSTR name = nullptr, class_name = nullptr;
    BOOL enabled = FALSE, focused = FALSE;
    RECT box{};
    element->get_CachedName(&name);
    element->get_CachedClassName(&class_name);
    element->get_CachedIsEnabled(&enabled);
    element->get_CachedHasKeyboardFocus(&focused);
    element->get_CachedBoundingRectangle(&box);
    node.role = take(class_name) == "#32770" ? "dialog" : sfb::uia_role(type);
    node.title = take(name);
    node.enabled = enabled != FALSE;
    node.focused = focused != FALSE;
    node.secure = secure;
    node.bounds = {box.left, box.top, static_cast<std::uint32_t>(std::max<LONG>(box.right - box.left, 0)),
                   static_cast<std::uint32_t>(std::max<LONG>(box.bottom - box.top, 0))};
    if (secure) return true;
    VARIANT offered;
    VariantInit(&offered);
    const bool has_value = SUCCEEDED(element->GetCachedPropertyValue(UIA_IsValuePatternAvailablePropertyId, &offered)) &&
                           offered.vt == VT_BOOL && offered.boolVal != VARIANT_FALSE;
    VariantClear(&offered);
    if (!has_value) return true;
    const auto value = pattern_of<IUIAutomationValuePattern>(element, UIA_ValuePatternId);
    if (!value) return true;
    BSTR text = nullptr;
    BOOL read_only = TRUE;
    if (SUCCEEDED(value->get_CurrentValue(&text))) {
        node.value = take(text);
        node.has_value = true;
    }
    if (type == UIA_DocumentControlTypeId && SUCCEEDED(value->get_CurrentIsReadOnly(&read_only)) && !read_only) node.role = "text_area";
    return true;
}

enum class Next { Descend, Skip, Stop };

template <class Visit>
void walk_tree(const Automation& ui, HWND window, Visit visit) {
    struct Branch {
        Element element;
        std::string parent;
        std::uint32_t depth = 0;
    };
    std::deque<Branch> pending(1);
    if (FAILED(ui.client->ElementFromHandleBuildCache(window, ui.cache.get(), pending.front().element.put())) ||
        !pending.front().element)
        return;
    pending.front().parent = handle_id(window);
    const ULONGLONG deadline = GetTickCount64() + kWalkMs;
    std::size_t seen = 1;
    while (!pending.empty() && GetTickCount64() < deadline) {
        Branch branch = std::move(pending.front());
        pending.pop_front();
        const Next next = visit(branch.element.get(), branch.parent, branch.depth);
        if (next == Next::Stop) return;
        if (next == Next::Skip) continue;
        Element child;
        HRESULT found = ui.walker->GetFirstChildElementBuildCache(branch.element.get(), ui.cache.get(), child.put());
        while (SUCCEEDED(found) && child && seen < kMaxVisited && GetTickCount64() < deadline) {
            ++seen;
            Element sibling;
            found = ui.walker->GetNextSiblingElementBuildCache(child.get(), ui.cache.get(), sibling.put());
            Branch below;
            below.element = std::move(child);
            below.parent = branch.parent;
            below.depth = branch.depth + 1;
            pending.push_back(std::move(below));
            child = std::move(sibling);
        }
    }
}

std::string node_id(HWND window, IUIAutomationElement* element) {
    const std::string runtime = runtime_id(element);
    return runtime.empty() ? runtime : "uia:" + std::to_string(window_id(window)) + ":" + runtime;
}

bool observe_uia(HWND window, sfb::Snapshot& snapshot) {
    const Automation ui;
    if (!ui.ready) return false;
    std::vector<sfb::Node>& nodes = snapshot.nodes;
    bool focused = nodes.front().focused;
    const std::string root = nodes.front().id;
    walk_tree(ui, window, [&](IUIAutomationElement* element, std::string& parent, std::uint32_t depth) {
        if (depth == 0) return Next::Descend;
        const bool secure = cached_password(element);
        const Next next = secure ? Next::Skip : Next::Descend;
        sfb::Node node;
        if (!read_node(element, secure, node)) return next;
        const bool labeled = !node.title.empty() || !node.value.empty();
        if (!node.focused && (!node.bounds.w || !node.bounds.h || !(secure || labeled || sfb::interactive(node.role)))) return next;
        node.id = node_id(window, element);
        if (node.id.empty()) return next;
        node.parent_id = parent;
        node.depth = depth;
        focused = focused || node.focused;
        parent = node.id;
        nodes.push_back(std::move(node));
        return nodes.size() >= kMaxNodes ? Next::Stop : next;
    });
    if (nodes.size() <= 1) return false;
    Element active;
    if (!focused && SUCCEEDED(ui.client->GetFocusedElementBuildCache(ui.cache.get(), active.put())) && active &&
        GetForegroundWindow() == window) {
        sfb::Node node;
        if (read_node(active.get(), inside_password(ui, active.get()), node) && !(node.id = node_id(window, active.get())).empty()) {
            node.focused = true;
            node.parent_id = root;
            node.depth = 1;
            const auto same = std::find_if(nodes.begin(), nodes.end(), [&](const sfb::Node& n) { return n.id == node.id; });
            if (same != nodes.end()) {
                same->focused = true;
            } else {
                if (nodes.size() >= kMaxNodes) nodes.pop_back();
                nodes.push_back(std::move(node));
            }
        }
    }
    return true;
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
    snapshot.window_id = window_id(window);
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
    if (!observe_uia(window, snapshot)) {
        Walk walk{window, info.hwndFocus, &snapshot};
        EnumChildWindows(window, visit, reinterpret_cast<LPARAM>(&walk));
    }
    return {true, sfb::snapshot_json(snapshot)};
}

Reply cursor_pos() {
    POINT at{};
    if (!GetCursorPos(&at)) return {false, sfb::failure_json("failed", "cursor position unavailable")};
    return {true, sfb::cursor_json({at.x, at.y})};
}

bool element_uia(POINT point, bool secure, sfb::Element& out) {
    const Automation ui;
    Element element;
    sfb::Node node;
    if (!ui.ready || FAILED(ui.client->ElementFromPointBuildCache(point, ui.cache.get(), element.put())) || !element ||
        !read_node(element.get(), secure || inside_password(ui, element.get()), node))
        return false;
    out.role = node.role;
    out.bounds = node.bounds;
    out.secure = node.secure;
    if (!node.secure) {
        out.title = node.title;
        out.value = node.value;
    }
    return true;
}

Reply element_at(const sfb::Request& r) {
    POINT point{r.point.x, r.point.y};
    if (!r.has_point && !GetCursorPos(&point)) return {false, sfb::failure_json("failed", "cursor position unavailable")};
    const HWND window = WindowFromPoint(point);
    if (!window) return {false, sfb::failure_json("target_not_found", "no window at point")};
    const HWND ancestor = GetAncestor(window, GA_ROOT), root = ancestor ? ancestor : window;
    DWORD pid = 0;
    GetWindowThreadProcessId(root, &pid);
    wchar_t class_name[256] = {};
    GetClassNameW(window, class_name, 256);
    const sfb::Control control = sfb::classify(sfw::narrow(class_name), static_cast<std::uint32_t>(GetWindowLongW(window, GWL_STYLE)));
    sfb::Element element;
    const bool masked = control.secure || (control.editable && masks_input(window));
    element.app_name = process_name(pid);
    element.window_id = window_id(root);
    if (!masked || root != window) element.window_title = caption(root);
    if (element_uia(point, masked, element)) return {true, sfb::element_json(element)};
    element.role = control.role;
    element.bounds = bounds_of(window);
    element.secure = masked;
    if (!element.secure) {
        if (control.editable) element.value = control_text(window);
        else element.title = caption(window);
    }
    return {true, sfb::element_json(element)};
}

bool locate(const Automation& ui, const std::string& id, Element& out) {
    sfb::NodeRef ref;
    if (!ui.ready || !sfb::parse_node_id(id, ref)) return false;
    const HWND window = reinterpret_cast<HWND>(static_cast<std::uintptr_t>(ref.window));
    if (!IsWindow(window)) return false;
    if (ref.runtime.empty())
        return SUCCEEDED(ui.client->ElementFromHandleBuildCache(window, ui.cache.get(), out.put())) && out;
    Element active;
    if (SUCCEEDED(ui.client->GetFocusedElementBuildCache(ui.cache.get(), active.put())) && active &&
        runtime_id(active.get()) == ref.runtime) {
        out = std::move(active);
        return true;
    }
    walk_tree(ui, window, [&](IUIAutomationElement* element, std::string&, std::uint32_t) {
        if (runtime_id(element) != ref.runtime) return cached_password(element) ? Next::Skip : Next::Descend;
        element->AddRef();
        *out.put() = element;
        return Next::Stop;
    });
    return static_cast<bool>(out);
}

HRESULT perform(IUIAutomationElement* element, const std::string& verb) {
    const bool press = verb == "press" || verb == "click" || verb == "invoke" || verb == "confirm" || verb == "pick" || verb == "open";
    if (press)
        if (const auto invoke = pattern_of<IUIAutomationInvokePattern>(element, UIA_InvokePatternId)) return invoke->Invoke();
    if (press || verb == "toggle")
        if (const auto toggle = pattern_of<IUIAutomationTogglePattern>(element, UIA_TogglePatternId)) return toggle->Toggle();
    if (press || verb == "expand" || verb == "collapse")
        if (const auto branch = pattern_of<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId)) {
            ExpandCollapseState state = ExpandCollapseState_LeafNode;
            const HRESULT known = branch->get_CurrentExpandCollapseState(&state);
            if (FAILED(known)) return known;
            if (state != ExpandCollapseState_LeafNode) {
                const bool collapse = verb == "collapse" || (press && state == ExpandCollapseState_Expanded);
                return collapse ? branch->Collapse() : branch->Expand();
            }
        }
    if (press || verb == "select")
        if (const auto item = pattern_of<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId)) return item->Select();
    if (verb == "showmenu") {
        Held<IUIAutomationElement3> menu;
        if (SUCCEEDED(element->QueryInterface(__uuidof(IUIAutomationElement3), menu.raw())) && menu) return menu->ShowContextMenu();
    }
    return E_NOTIMPL;
}

Reply settle(const sfb::Request& r, HRESULT result, const char* done, const std::string& unsupported) {
    if (SUCCEEDED(result)) return outcome(r.op, true, done);
    if (result == static_cast<HRESULT>(UIA_E_TIMEOUT)) return outcome(r.op, true, "sent; the application has not answered yet");
    if (result == static_cast<HRESULT>(UIA_E_ELEMENTNOTENABLED)) return outcome(r.op, false, "node is disabled: " + r.node_id);
    if (result == E_NOTIMPL) return outcome(r.op, false, unsupported);
    char code[16] = {};
    std::snprintf(code, sizeof(code), "0x%08lx", static_cast<unsigned long>(result));
    return outcome(r.op, false, std::string("UI Automation failed: ") + code);
}

Reply ax_action(const sfb::Request& r) {
    const Automation ui;
    Element element;
    if (!locate(ui, r.node_id, element)) return outcome(r.op, false, "node not found: " + r.node_id);
    std::string verb = sfb::lower(r.action);
    if (verb.compare(0, 2, "ax") == 0) verb.erase(0, 2);
    verb.erase(std::remove(verb.begin(), verb.end(), '_'), verb.end());
    return settle(r, perform(element.get(), verb), "performed", "node does not support " + r.action);
}

Reply ax_set_value(const sfb::Request& r) {
    const Automation ui;
    Element element;
    if (!locate(ui, r.node_id, element)) return outcome(r.op, false, "node not found: " + r.node_id);
    BOOL password = TRUE, read_only = FALSE;
    if (FAILED(element->get_CurrentIsPassword(&password)) || password || inside_password(ui, element.get()))
        return outcome(r.op, false, "blocked: secure field");
    const auto value = pattern_of<IUIAutomationValuePattern>(element.get(), UIA_ValuePatternId);
    if (!value) return outcome(r.op, false, "node does not support a value: " + r.node_id);
    if (SUCCEEDED(value->get_CurrentIsReadOnly(&read_only)) && read_only) return outcome(r.op, false, "node is read-only: " + r.node_id);
    const std::wstring wide = sfw::widen(r.value);
    const BSTR text = SysAllocStringLen(wide.data(), static_cast<UINT>(wide.size()));
    if (!text) return outcome(r.op, false, "out of memory");
    const HRESULT result = value->SetValue(text);
    SysFreeString(text);
    return settle(r, result, "value set", "node does not support a value: " + r.node_id);
}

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

std::vector<unsigned char> encode_jpeg(int width, int height, void* pixels, int target_width, int target_height) {
    CLSID jpeg = {0x557CF401, 0x1A04, 0x11D3, {0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E}};
    std::vector<unsigned char> out;
    Gdiplus::GdiplusStartupInput startup;
    ULONG_PTR token = 0;
    if (Gdiplus::GdiplusStartup(&token, &startup, nullptr) != Gdiplus::Ok) return out;
    find_encoder(L"image/jpeg", jpeg);
    IStream* stream = nullptr;
    if (SUCCEEDED(CreateStreamOnHGlobal(nullptr, TRUE, &stream))) {
        Gdiplus::Bitmap image(width, height, width * 4, PixelFormat32bppRGB, static_cast<BYTE*>(pixels));
        std::unique_ptr<Gdiplus::Bitmap> scaled;
        if (width != target_width) {
            scaled.reset(new Gdiplus::Bitmap(target_width, target_height, PixelFormat32bppRGB));
            Gdiplus::Graphics graphics(scaled.get());
            graphics.SetInterpolationMode(Gdiplus::InterpolationModeHighQualityBilinear);
            if (graphics.DrawImage(&image, 0, 0, target_width, target_height) != Gdiplus::Ok) {
                stream->Release();
                stream = nullptr;
            }
        }
        ULONG quality = 70;
        Gdiplus::EncoderParameters parameters{};
        parameters.Count = 1;
        parameters.Parameter[0].Guid = Gdiplus::EncoderQuality;
        parameters.Parameter[0].Type = Gdiplus::EncoderParameterValueTypeLong;
        parameters.Parameter[0].NumberOfValues = 1;
        parameters.Parameter[0].Value = &quality;
        STATSTG stat{};
        HGLOBAL memory = nullptr;
        if (stream && (scaled ? scaled.get() : &image)->Save(stream, &jpeg, &parameters) == Gdiplus::Ok &&
            SUCCEEDED(stream->Stat(&stat, STATFLAG_NONAME)) &&
            SUCCEEDED(GetHGlobalFromStream(stream, &memory))) {
            const auto* bytes = static_cast<const unsigned char*>(GlobalLock(memory));
            if (bytes) {
                out.assign(bytes, bytes + stat.cbSize.QuadPart);
                GlobalUnlock(memory);
            }
        }
        if (stream) stream->Release();
    }
    Gdiplus::GdiplusShutdown(token);
    return out;
}

struct DesktopFrame {
    int width = 0, height = 0;
    std::vector<std::uint8_t> pixels;
    std::string hash;
    std::uint64_t seq = 0;

    void copy(int w, int h, const void* source, std::size_t pitch) {
        width = w;
        height = h;
        const auto stride = static_cast<std::size_t>(w) * 4;
        pixels.resize(stride * h);
        const auto* bytes = static_cast<const std::uint8_t*>(source);
        for (int y = 0; y < h; ++y)
            std::memcpy(pixels.data() + y * stride, bytes + y * pitch, stride);
        hash = sfb::desktop_hash(pixels.data(), w, h);
    }
};

using Frame = std::shared_ptr<DesktopFrame>;

Frame gdi_frame(bool hash_only) {
    const int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    if (w <= 0 || h <= 0) return {};
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(info.bmiHeader);
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    const HDC screen = GetDC(nullptr);
    if (!screen) return {};
    const HDC memory = CreateCompatibleDC(screen);
    void* pixels = nullptr;
    const HBITMAP bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &pixels, nullptr, 0);
    Frame frame;
    if (memory && bitmap && pixels) {
        const HGDIOBJ previous = SelectObject(memory, bitmap);
        if (previous && BitBlt(memory, 0, 0, w, h, screen, 0, 0, SRCCOPY | CAPTUREBLT)) {
            GdiFlush();
            frame = std::make_shared<DesktopFrame>();
            if (hash_only) frame->hash = sfb::desktop_hash(static_cast<const std::uint8_t*>(pixels), w, h);
            else frame->copy(w, h, pixels, static_cast<std::size_t>(w) * 4);
        }
        SelectObject(memory, previous);
    }
    if (bitmap) DeleteObject(bitmap);
    if (memory) DeleteDC(memory);
    ReleaseDC(nullptr, screen);
    return frame;
}

class Duplication {
    Held<ID3D11Device> device;
    Held<ID3D11DeviceContext> context;
    Held<IDXGIOutputDuplication> duplication;
    Held<ID3D11Texture2D> staging;
    int width = 0, height = 0;

public:
    bool open() {
        Held<IDXGIDevice> dxgi;
        Held<IDXGIAdapter> adapter;
        if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                     nullptr, 0, D3D11_SDK_VERSION, device.put(), nullptr, context.put())) ||
            FAILED(device->QueryInterface(__uuidof(IDXGIDevice), dxgi.raw())) ||
            FAILED(dxgi->GetAdapter(adapter.put()))) return false;
        for (UINT index = 0;; ++index) {
            Held<IDXGIOutput> output;
            DXGI_OUTPUT_DESC desc{};
            if (FAILED(adapter->EnumOutputs(index, output.put()))) return false;
            if (FAILED(output->GetDesc(&desc)) || !desc.AttachedToDesktop ||
                desc.DesktopCoordinates.left || desc.DesktopCoordinates.top) continue;
            if (desc.Rotation != DXGI_MODE_ROTATION_IDENTITY) return false;
            Held<IDXGIOutput1> output1;
            if (FAILED(output->QueryInterface(__uuidof(IDXGIOutput1), output1.raw())) ||
                FAILED(output1->DuplicateOutput(device.get(), duplication.put()))) return false;
            width = desc.DesktopCoordinates.right;
            height = desc.DesktopCoordinates.bottom;
            D3D11_TEXTURE2D_DESC texture{};
            texture.Width = static_cast<UINT>(width);
            texture.Height = static_cast<UINT>(height);
            texture.MipLevels = texture.ArraySize = texture.SampleDesc.Count = 1;
            texture.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
            texture.Usage = D3D11_USAGE_STAGING;
            texture.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            return SUCCEEDED(device->CreateTexture2D(&texture, nullptr, staging.put()));
        }
    }

    HRESULT next(DesktopFrame& frame, bool have_frame) {
        DXGI_OUTDUPL_FRAME_INFO info{};
        Held<IDXGIResource> resource;
        HRESULT hr = duplication->AcquireNextFrame(100, &info, resource.put());
        if (FAILED(hr)) return hr;
        if (have_frame && !info.LastPresentTime.QuadPart) {
            hr = duplication->ReleaseFrame();
            return FAILED(hr) ? hr : S_FALSE;
        }
        Held<ID3D11Texture2D> desktop;
        hr = resource->QueryInterface(__uuidof(ID3D11Texture2D), desktop.raw());
        if (SUCCEEDED(hr)) context->CopyResource(staging.get(), desktop.get());
        const HRESULT released = duplication->ReleaseFrame();
        if (FAILED(hr)) return hr;
        if (FAILED(released)) return released;
        D3D11_MAPPED_SUBRESOURCE mapped{};
        hr = context->Map(staging.get(), 0, D3D11_MAP_READ, 0, &mapped);
        if (FAILED(hr)) return hr;
        frame.copy(width, height, mapped.pData, mapped.RowPitch);
        context->Unmap(staging.get(), 0);
        return S_OK;
    }
};

class DxgiFrameStream {
    using Clock = std::chrono::steady_clock;
    std::mutex mutex;
    std::condition_variable changed;
    std::atomic<bool> stopping{false};
    std::thread worker;
    Frame latest;
    std::string last_hash;
    std::uint64_t seq = 0;

    void stamp(DesktopFrame& frame) {
        if (last_hash != frame.hash) {
            last_hash = frame.hash;
            ++seq;
            changed.notify_all();
        }
        frame.seq = seq;
    }

    void stream() {
        Frame spare;
        while (!stopping) {
            bool lost = false;
            {
                Duplication source;
                if (source.open()) {
                    while (!stopping) {
                        if (!spare || spare.use_count() != 1) spare = std::make_shared<DesktopFrame>();
                        const HRESULT hr = source.next(*spare, latest != nullptr);
                        if (hr == DXGI_ERROR_WAIT_TIMEOUT || hr == S_FALSE) continue;
                        if (FAILED(hr)) {
                            lost = hr == DXGI_ERROR_ACCESS_LOST;
                            break;
                        }
                        const std::lock_guard<std::mutex> lock(mutex);
                        stamp(*spare);
                        latest.swap(spare);
                    }
                }
            }
            std::unique_lock<std::mutex> lock(mutex);
            latest.reset();
            changed.notify_all();
            changed.wait_for(lock, std::chrono::milliseconds(lost ? 100 : 3000), [&] { return stopping.load(); });
        }
    }

    Frame current(std::unique_lock<std::mutex>& lock, bool hash_only) {
        if (latest) return latest;
        lock.unlock();
        Frame fallback = gdi_frame(hash_only);
        lock.lock();
        if (latest) return latest;
        if (fallback) stamp(*fallback);
        return fallback;
    }

public:
    void start() {
        try {
            worker = std::thread(&DxgiFrameStream::stream, this);
        } catch (const std::system_error&) {
            stopping = true;
        }
    }

    ~DxgiFrameStream() { stop(); }

    void stop() {
        {
            const std::lock_guard<std::mutex> lock(mutex);
            stopping = true;
        }
        changed.notify_all();
        if (worker.joinable()) worker.join();
    }

    Reply capture(bool hash_only) {
        std::unique_lock<std::mutex> lock(mutex);
        const auto frame = current(lock, hash_only);
        lock.unlock();
        if (!frame) return {false, sfb::failure_json("failed", "screen capture failed")};
        if (hash_only) return {true, sfb::frame_json(sfb::kHashWidth, sfb::kHashHeight, 1, {}, frame->hash)};
        const int w = std::min(frame->width, 1920);
        const int h = std::max(1, frame->height * w / frame->width);
        const auto jpeg = encode_jpeg(frame->width, frame->height, frame->pixels.data(), w, h);
        if (jpeg.empty()) return {false, sfb::failure_json("failed", "JPEG encoding failed")};
        return {true, sfb::frame_json(static_cast<std::uint32_t>(w), static_cast<std::uint32_t>(h),
                                      static_cast<double>(w) / frame->width, sfb::base64(jpeg.data(), jpeg.size()), frame->hash)};
    }

    Reply wait_frame_change(const sfb::Request& request) {
        const auto start = Clock::now();
        const auto deadline = start + std::chrono::milliseconds(request.timeout_ms);
        std::unique_lock<std::mutex> lock(mutex);
        auto frame = current(lock, true);
        const auto baseline = request.since_hash.value_or("");
        while ((!frame || frame->hash == baseline) && Clock::now() < deadline) {
            frame.reset();
            if (latest) {
                changed.wait_until(lock, deadline, [&] { return !latest || latest->hash != baseline; });
            } else {
                changed.wait_until(lock, std::min(deadline, Clock::now() + std::chrono::milliseconds(40)),
                                   [&] { return latest != nullptr; });
            }
            frame = current(lock, true);
        }
        if (!frame) return {false, sfb::failure_json("failed", "fingerprint unavailable")};
        const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now() - start).count();
        return {true, sfb::change_json(frame->hash != baseline, frame->hash, static_cast<std::uint64_t>(elapsed), frame->seq)};
    }
};

DxgiFrameStream g_frames;

std::atomic<bool> g_cancelled{false};
std::mutex g_input_mutex;
sfb::CursorSpeed g_speed;

bool send(std::vector<INPUT>& inputs, bool cleanup = false) {
    if (!cleanup && g_cancelled) return false;
    return inputs.empty() || SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT)) == inputs.size();
}

INPUT mouse_input(DWORD flags, DWORD data = 0) {
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flags;
    in.mi.mouseData = data;
    in.mi.dwExtraInfo = sfo::kInputMarker;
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

INPUT key_input(WORD vk, WORD scan, DWORD flags) {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = scan;
    in.ki.dwFlags = flags;
    in.ki.dwExtraInfo = sfo::kInputMarker;
    return in;
}

INPUT key_event(const sfb::Key& key, bool down) {
    return key_input(key.vk, static_cast<WORD>(MapVirtualKeyW(key.vk, MAPVK_VK_TO_VSC)),
                     (down ? 0 : KEYEVENTF_KEYUP) | (key.extended ? KEYEVENTF_EXTENDEDKEY : 0));
}

INPUT button_input(sfb::Button button, bool down) {
    static const DWORD downs[] = {MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_MIDDLEDOWN};
    static const DWORD ups[] = {MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_MIDDLEUP};
    int index = static_cast<int>(button);
    if (GetSystemMetrics(SM_SWAPBUTTON) && index < 2) index = 1 - index;
    return mouse_input(down ? downs[index] : ups[index]);
}

std::vector<sfb::Key> g_held;
std::optional<sfb::Button> g_drag;

std::vector<sfb::Key>::iterator held_key(const sfb::Key& key) {
    return std::find_if(g_held.begin(), g_held.end(), [&](const sfb::Key& other) { return other.vk == key.vk; });
}

bool release_held() {
    const std::lock_guard<std::mutex> lock(g_input_mutex);
    std::vector<INPUT> inputs;
    if (g_drag) inputs.push_back(button_input(*g_drag, false));
    for (auto key = g_held.rbegin(); key != g_held.rend(); ++key) inputs.push_back(key_event(*key, false));
    if (!send(inputs, true)) return false;
    g_drag.reset();
    g_held.clear();
    return true;
}

class InputStop {
    HANDLE signal = CreateEventW(nullptr, TRUE, FALSE, sfo::kStopEvent);
    HANDLE done = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    std::thread watcher;

public:
    InputStop() {
        if (!signal || !done) return;
        watcher = std::thread([this] {
            const HANDLE events[] = {done, signal};
            while (WaitForMultipleObjects(2, events, FALSE, INFINITE) == WAIT_OBJECT_0 + 1) {
                g_cancelled = true;
                release_held();
                ResetEvent(signal);
            }
        });
    }
    ~InputStop() {
        if (watcher.joinable()) {
            SetEvent(done);
            watcher.join();
        }
        if (signal) CloseHandle(signal);
        if (done) CloseHandle(done);
    }
};

Reply key_hold(const sfb::Request& r) {
    const std::lock_guard<std::mutex> lock(g_input_mutex);
    sfb::Key key;
    if (!sfb::map_key(r.key, key) || sfb::media(key)) return outcome(r.op, false, "invalid arguments: key must be a known key name");
    std::vector<INPUT> inputs{key_event(key, r.down)};
    if (!send(inputs)) return outcome(r.op, false, "SendInput was blocked");
    const auto held = held_key(key);
    if (r.down && held == g_held.end()) g_held.push_back(key);
    if (!r.down && held != g_held.end()) g_held.erase(held);
    return outcome(r.op, true, r.down ? "key down" : "key up");
}

Reply reset_input(const sfb::Request& r) {
    const bool ok = release_held();
    return outcome(r.op, ok, ok ? "released" : "SendInput was blocked");
}

bool glide(sfb::Point from, sfb::Point to, sfb::CursorSpeed speed) {
    const auto points = sfb::glide_points(from, to, speed.steps);
    const ULONGLONG start = GetTickCount64();
    std::uint32_t step = 0;
    for (const auto& p : points) {
        const ULONGLONG due = start + static_cast<ULONGLONG>(speed.duration_ms) * ++step / speed.steps;
        const ULONGLONG now = GetTickCount64();
        if (due > now) Sleep(static_cast<DWORD>(due - now));
        if (g_cancelled || (GetAsyncKeyState(VK_ESCAPE) & 0x8000)) return false;
        INPUT move = move_input(p);
        if (SendInput(1, &move, sizeof(INPUT)) != 1) return false;
    }
    return true;
}

Reply pointer(const sfb::Request& r) {
    const bool drag = r.op == sfb::Op::Drag;
    if (drag ? !on_screen(r.from) || !on_screen(r.to) : r.has_point && !on_screen(r.point))
        return outcome(r.op, false, "point is outside the desktop");
    std::vector<INPUT> inputs, release;
    const auto speed = r.op == sfb::Op::Scroll ? sfb::CursorSpeed{} : r.speed.value_or(g_speed);
    if (r.has_point || drag) {
        const auto target = drag ? r.from : r.point;
        if (speed.steps) {
            POINT start{};
            if (!GetCursorPos(&start) || !glide({start.x, start.y}, target, speed))
                return outcome(r.op, false, "cursor glide interrupted");
        } else {
            inputs.push_back(move_input(target));
        }
    }
    for (const auto& name : r.modifiers) {
        const std::lock_guard<std::mutex> lock(g_input_mutex);
        sfb::Key key;
        if (!sfb::map_key(name, key) || held_key(key) != g_held.end()) continue;
        inputs.push_back(key_event(key, true));
        release.insert(release.begin(), key_event(key, false));
    }
    bool ok = true;
    if (r.op == sfb::Op::Click) {
        for (std::uint32_t i = 0; i < r.clicks; ++i) {
            inputs.push_back(button_input(r.button, true));
            inputs.push_back(button_input(r.button, false));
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
        inputs.push_back(button_input(r.button, true));
        {
            const std::lock_guard<std::mutex> lock(g_input_mutex);
            ok = send(inputs);
            if (ok) g_drag = r.button;
        }
        if (ok && speed.steps) ok = glide(r.from, r.to, speed);
        else if (ok) {
            inputs = {move_input(r.to)};
            ok = send(inputs);
        }
        const std::lock_guard<std::mutex> lock(g_input_mutex);
        if (g_drag) {
            inputs = {button_input(r.button, false)};
            if (send(inputs, true)) g_drag.reset();
            else ok = false;
        }
    } else {
        ok = send(inputs);
    }
    ok = send(release, true) && ok && !g_cancelled;
    return outcome(r.op, ok, ok ? "sent" : "SendInput was blocked");
}

bool tap_combo(const sfb::Stroke& stroke) {
    std::vector<INPUT> inputs, release;
    for (const auto& key : stroke.modifiers) inputs.push_back(key_event(key, true));
    for (const auto& key : stroke.keys) {
        inputs.push_back(key_event(key, true));
        inputs.push_back(key_event(key, false));
    }
    for (auto key = stroke.modifiers.rbegin(); key != stroke.modifiers.rend(); ++key) inputs.push_back(key_event(*key, false));
    if (send(inputs)) return true;
    for (const auto& key : stroke.keys) release.push_back(key_event(key, false));
    for (const auto& key : stroke.modifiers) release.push_back(key_event(key, false));
    send(release, true);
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
    if (!GetSystemDirectoryW(system, MAX_PATH)) return false;
    const HRESULT init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    SHELLEXECUTEINFOW info{};
    info.cbSize = sizeof(info);
    info.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    info.lpVerb = L"open";
    info.lpFile = target.c_str();
    info.lpDirectory = system;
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

struct FindWindowByPid {
    DWORD pid = 0;
    HWND found = nullptr;
};

BOOL CALLBACK enum_pid_window(HWND hwnd, LPARAM lparam) {
    auto* state = reinterpret_cast<FindWindowByPid*>(lparam);
    if (!IsWindowVisible(hwnd) || GetWindow(hwnd, GW_OWNER) != nullptr) return TRUE;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == state->pid) {
        state->found = hwnd;
        return FALSE;
    }
    return TRUE;
}

Reply focus_app(const sfb::Request& r) {
    HWND target = nullptr;
    if (r.window_id != 0) {
        HWND candidate = reinterpret_cast<HWND>(static_cast<std::uintptr_t>(r.window_id));
        if (IsWindow(candidate)) target = candidate;
    }
    if (!target && r.app_pid != 0) {
        FindWindowByPid search{static_cast<DWORD>(r.app_pid), nullptr};
        EnumWindows(enum_pid_window, reinterpret_cast<LPARAM>(&search));
        target = search.found;
    }
    if (target) {
        if (IsIconic(target)) ShowWindow(target, SW_RESTORE);
        const bool ok = SetForegroundWindow(target) != FALSE;
        return outcome(r.op, ok, ok ? "focused window" : "failed to focus window");
    }
    if (!r.app_name.empty()) return open_app(r);
    return outcome(r.op, false, "target window not found");
}

Reply open_url(const sfb::Request& r) {
    if (!sfb::safe_url(r.url)) return outcome(r.op, false, "blocked: only http and https URLs are allowed");
    const bool ok = shell_open(sfw::widen(r.url));
    return outcome(r.op, ok, ok ? "opened " + r.url : "no handler opened the URL");
}

struct Handle {
    HANDLE value = nullptr;
    explicit Handle(HANDLE h = nullptr) : value(h) {}
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    void close() {
        if (value && value != INVALID_HANDLE_VALUE) CloseHandle(value);
        value = nullptr;
    }
    ~Handle() { close(); }
};

struct Utterance {
    std::int64_t start = 0, end = 0;
    std::vector<std::int16_t> pcm;
    Utterance() { pcm.reserve(13 * sfb::kMicRate); }
    ~Utterance() {
        if (!pcm.empty()) SecureZeroMemory(pcm.data(), pcm.size() * sizeof(std::int16_t));
    }

    bool write_wav(HANDLE pipe) const {
        const DWORD bytes = static_cast<DWORD>(pcm.size() * sizeof(std::int16_t));
        const DWORD size = bytes + 36;
        const DWORD rate = sfb::kMicRate, per_second = rate * 2;
        char header[] = "RIFF....WAVEfmt \x10\0\0\0\x01\0\x01\0........\x02\0\x10\0data....";
        static_assert(sizeof(header) == 45);
        std::memcpy(header + 4, &size, 4);
        std::memcpy(header + 24, &rate, 4);
        std::memcpy(header + 28, &per_second, 4);
        std::memcpy(header + 40, &bytes, 4);
        DWORD written = 0;
        return WriteFile(pipe, header, 44, &written, nullptr) && written == 44 &&
               WriteFile(pipe, pcm.data(), bytes, &written, nullptr) && written == bytes;
    }
};

std::string transcribe(const std::wstring& path, const Utterance& audio, const std::atomic<bool>& stopping) {
    SECURITY_ATTRIBUTES inherit{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
    Handle input, writer, reader, output;
    if (!CreatePipe(&input.value, &writer.value, &inherit, 0) || !CreatePipe(&reader.value, &output.value, &inherit, 0) ||
        !SetHandleInformation(writer.value, HANDLE_FLAG_INHERIT, 0) ||
        !SetHandleInformation(reader.value, HANDLE_FLAG_INHERIT, 0)) return {};
    Handle errors(CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &inherit, OPEN_EXISTING, 0, nullptr));
    Handle job(CreateJobObjectW(nullptr, nullptr));
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (errors.value == INVALID_HANDLE_VALUE || !job.value ||
        !SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &limits, sizeof(limits))) return {};
    STARTUPINFOEXW extended{};
    STARTUPINFOW& startup = extended.StartupInfo;
    startup.cb = sizeof(extended);
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdInput = input.value;
    startup.hStdOutput = output.value;
    startup.hStdError = errors.value;
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
    if (!size) return {};
    std::vector<BYTE> storage(size);
    extended.lpAttributeList = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
    if (!InitializeProcThreadAttributeList(extended.lpAttributeList, 1, 0, &size)) return {};
    HANDLE handles[] = {input.value, output.value, errors.value};
    const BOOL restricted = UpdateProcThreadAttribute(extended.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                                       handles, sizeof(handles), nullptr, nullptr);
    const auto name = path.substr(path.find_last_of(L"\\/") + 1);
    std::wstring command = L"\"" + path + L"\"";
    if (CompareStringOrdinal(name.c_str(), -1, L"whisper-cli.exe", -1, TRUE) == CSTR_EQUAL)
        command += L" -f - --no-timestamps";
    PROCESS_INFORMATION child{};
    const BOOL launched = restricted && CreateProcessW(path.c_str(), command.data(), nullptr, nullptr, TRUE,
                                                       CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
                                                       nullptr, nullptr, &startup, &child);
    DeleteProcThreadAttributeList(extended.lpAttributeList);
    if (!launched) return {};
    Handle process(child.hProcess), primary(child.hThread);
    input.close();
    output.close();
    if (!AssignProcessToJobObject(job.value, process.value) || ResumeThread(primary.value) == MAXDWORD) {
        TerminateProcess(process.value, 1);
        return {};
    }
    bool sent = false;
    std::thread feed;
    try {
        feed = std::thread([&] {
            sent = audio.write_wav(writer.value);
            writer.close();
        });
    } catch (const std::system_error&) {
        return {};
    }
    const ULONGLONG start = GetTickCount64();
    std::string text;
    constexpr std::size_t limit = 16384;
    text.reserve(limit);
    bool success = false;
    while (!stopping && GetTickCount64() - start < 15000 && text.size() < limit) {
        const bool exited = WaitForSingleObject(process.value, 0) == WAIT_OBJECT_0;
        DWORD pending = 0;
        if (PeekNamedPipe(reader.value, nullptr, 0, nullptr, &pending, nullptr) && pending) {
            char buffer[1024];
            DWORD count = 0;
            if (!ReadFile(reader.value, buffer, std::min<DWORD>(pending, sizeof(buffer)), &count, nullptr) || !count) break;
            text.append(buffer, count);
            SecureZeroMemory(buffer, sizeof(buffer));
        } else if (exited) {
            DWORD exit_code = 1;
            success = GetExitCodeProcess(process.value, &exit_code) && exit_code == 0;
            break;
        } else {
            WaitForSingleObject(process.value, 15);
        }
    }
    job.close();
    feed.join();
    if (!success || !sent || stopping) return {};
    const auto first = text.find_first_not_of(" \r\n\t");
    if (first == std::string::npos || !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data(),
                                                          static_cast<int>(text.size()), nullptr, 0)) return {};
    return text.substr(first, text.find_last_not_of(" \r\n\t") - first + 1);
}

class WasapiMicStream {
    std::thread capture, recognizer;
    std::atomic<bool> stopping{false};
    std::mutex mutex;
    std::condition_variable ready;
    HRESULT status = E_FAIL;
    bool initialized = false, running = false;
    std::uint8_t level = 0;
    std::wstring program;
    std::deque<std::unique_ptr<Utterance>> pending;
    std::deque<sfb::Transcript> segments;

    static HRESULT open(Held<IAudioClient>& client, Held<IAudioCaptureClient>& source) {
        Held<IMMDeviceEnumerator> enumerator;
        Held<IMMDevice> mic;
        HRESULT hr = CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL, __uuidof(IMMDeviceEnumerator),
                                      enumerator.raw());
        if (FAILED(hr)) return hr;
        hr = enumerator->GetDefaultAudioEndpoint(eCapture, eConsole, mic.put());
        if (FAILED(hr)) return hr;
        hr = mic->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, client.raw());
        if (FAILED(hr)) return hr;
        WAVEFORMATEX format{};
        format.wFormatTag = WAVE_FORMAT_PCM;
        format.nChannels = 1;
        format.nSamplesPerSec = sfb::kMicRate;
        format.wBitsPerSample = 16;
        format.nBlockAlign = 2;
        format.nAvgBytesPerSec = format.nSamplesPerSec * format.nBlockAlign;
        hr = client->Initialize(AUDCLNT_SHAREMODE_SHARED,
                                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                                1000000, 0, &format, nullptr);
        if (FAILED(hr)) return hr;
        hr = client->GetService(__uuidof(IAudioCaptureClient), source.raw());
        if (FAILED(hr)) return hr;
        return client->Start();
    }

    void listen() {
        Apartment apartment;
        Held<IAudioClient> client;
        Held<IAudioCaptureClient> source;
        const HRESULT result = FAILED(apartment.entered) ? apartment.entered : open(client, source);
        {
            const std::lock_guard<std::mutex> lock(mutex);
            status = result;
            initialized = true;
            running = SUCCEEDED(status);
        }
        ready.notify_all();
        if (FAILED(result)) return;
        sfb::VoiceActivity voice;
        std::unique_ptr<Utterance> chunk;
        ULONGLONG last = GetTickCount64();
        while (!stopping) {
            BYTE* data = nullptr;
            UINT32 frames = 0;
            DWORD flags = 0;
            const HRESULT hr = source->GetBuffer(&data, &frames, &flags, nullptr, nullptr);
            if (FAILED(hr)) break;
            if (hr == AUDCLNT_S_BUFFER_EMPTY) {
                if (GetTickCount64() - last > 100) {
                    const std::lock_guard<std::mutex> lock(mutex);
                    level = 0;
                }
                Sleep(5);
                continue;
            }
            last = GetTickCount64();
            const auto* samples = (flags & AUDCLNT_BUFFERFLAGS_SILENT) ? nullptr : reinterpret_cast<const std::int16_t*>(data);
            const auto value = sfb::audio_level(sfb::pcm_rms(samples, frames));
            const bool complete = voice.append(value, frames);
            if (voice.length && !program.empty()) {
                if (!chunk) {
                    chunk = std::make_unique<Utterance>();
                    chunk->start = unix_ms() - static_cast<std::int64_t>(frames) * 1000 / sfb::kMicRate;
                }
                if (samples) chunk->pcm.insert(chunk->pcm.end(), samples, samples + frames);
                else chunk->pcm.insert(chunk->pcm.end(), frames, 0);
                if (value >= 30) chunk->end = unix_ms();
            }
            if (FAILED(source->ReleaseBuffer(frames))) break;
            const std::lock_guard<std::mutex> lock(mutex);
            level = value;
            if (complete) {
                voice = {};
                if (chunk) {
                    if (pending.size() == 4) pending.pop_front();
                    pending.push_back(std::move(chunk));
                    ready.notify_all();
                }
            }
        }
        client->Stop();
        client->Reset();
        const std::lock_guard<std::mutex> lock(mutex);
        running = false;
        level = 0;
    }

    void recognize() {
        std::unique_lock<std::mutex> lock(mutex);
        for (;;) {
            ready.wait(lock, [&] { return stopping || !pending.empty(); });
            if (stopping) return;
            auto chunk = std::move(pending.front());
            pending.pop_front();
            lock.unlock();
            auto text = transcribe(program, *chunk, stopping);
            lock.lock();
            if (!text.empty() && !stopping) {
                if (segments.size() == 64) segments.pop_front();
                segments.push_back({chunk->start, chunk->end, std::move(text)});
            }
        }
    }

    void clear_segments() {
        for (auto& item : segments) SecureZeroMemory(item.text.data(), item.text.size());
        segments.clear();
    }

public:
    ~WasapiMicStream() { stop(); }

    Reply start() {
        {
            const std::lock_guard<std::mutex> lock(mutex);
            if (running) return outcome(sfb::Op::AudioStart, true, "audio started");
        }
        stop();
        stopping = false;
        initialized = false;
        program = stt_program();
        try {
            capture = std::thread(&WasapiMicStream::listen, this);
            if (!program.empty()) recognizer = std::thread(&WasapiMicStream::recognize, this);
        } catch (const std::system_error&) {
            stop();
            return {false, sfb::failure_json("unsupported", "audio worker unavailable")};
        }
        std::unique_lock<std::mutex> lock(mutex);
        ready.wait(lock, [&] { return initialized; });
        if (running) return outcome(sfb::Op::AudioStart, true, "audio started");
        const bool denied = status == E_ACCESSDENIED;
        lock.unlock();
        stop();
        return {false, sfb::failure_json(denied ? "permission_denied" : "unsupported",
                                         denied ? "microphone access denied" : "default microphone unavailable")};
    }

    void stop() {
        {
            const std::lock_guard<std::mutex> lock(mutex);
            stopping = true;
        }
        ready.notify_all();
        if (capture.joinable()) capture.join();
        if (recognizer.joinable()) recognizer.join();
        pending.clear();
        clear_segments();
        level = 0;
        running = false;
    }

    Reply poll() {
        const std::lock_guard<std::mutex> lock(mutex);
        auto json = sfb::audio_poll_json(level, running, segments);
        clear_segments();
        return {true, std::move(json)};
    }
};

WasapiMicStream g_microphone;

Reply run(const sfb::Request& r) {
    g_cancelled = false;
    switch (r.op) {
    case sfb::Op::Permissions: return {true, sfb::permissions_json(desktop_available(), elevated())};
    case sfb::Op::AudioCaps: return {true, audio_caps()};
    case sfb::Op::AudioStart: return g_microphone.start();
    case sfb::Op::AudioPoll: return g_microphone.poll();
    case sfb::Op::AudioStop:
        g_microphone.stop();
        return outcome(r.op, true, "audio stopped");
    case sfb::Op::CursorPos: return cursor_pos();
    case sfb::Op::ElementAt: return element_at(r);
    case sfb::Op::Quit: return {true, sfb::quit_json()};
    case sfb::Op::Observe: return observe();
    case sfb::Op::Capture: return g_frames.capture(false);
    case sfb::Op::FrameHash: return g_frames.capture(true);
    case sfb::Op::WaitFrameChange: return g_frames.wait_frame_change(r);
    case sfb::Op::SetCursorSpeed:
        g_speed = *r.speed;
        return outcome(r.op, true, "cursor speed updated");
    case sfb::Op::Click:
    case sfb::Op::MoveCursor:
    case sfb::Op::Drag:
    case sfb::Op::Scroll: return pointer(r);
    case sfb::Op::TypeText: return type_text(r);
    case sfb::Op::Paste: return paste(r);
    case sfb::Op::KeyCombo: return key_combo(r);
    case sfb::Op::OpenApp: return open_app(r);
    case sfb::Op::FocusApp: return focus_app(r);
    case sfb::Op::OpenUrl: return open_url(r);
    case sfb::Op::KeyHold: return key_hold(r);
    case sfb::Op::ResetInput: return reset_input(r);
    case sfb::Op::AxAction: return ax_action(r);
    case sfb::Op::AxSetValue: return ax_set_value(r);
    }
    return {false, sfb::failure_json("unsupported", "operation is not available on Windows")};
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
    check(!sfb::parse_request(R"({"op":"audio_start","args":{"source":"bad"}})", request, error), "invalid audio_start");
    check(sfb::parse_request(R"({"op":"audio_stop"})", request, error) && run(request).ok, "audio_stop");
    check(sfb::parse_request(R"({"op":"audio_poll"})", request, error) &&
          run(request).json == sfb::audio_poll_json(0, false, {}), "audio_poll");
    std::vector<std::uint8_t> sample(4 * 4 * 4, 0x7f);
    const auto jpeg = encode_jpeg(4, 4, sample.data(), 4, 4);
    check(jpeg.size() > 4 && jpeg[0] == 0xFF && jpeg[1] == 0xD8 && jpeg[jpeg.size() - 2] == 0xFF && jpeg[jpeg.size() - 1] == 0xD9,
          "jpeg encoder");
    check(sfb::parse_request(R"({"op":"focus_app","args":{"app_pid":42,"window_id":7,"app_name":"Notepad"}})", request, error) &&
          request.op == sfb::Op::FocusApp && request.app_pid == 42 && request.window_id == 7, "focus_app parser");
    check(!sfb::parse_request(R"({"op":"focus_app","args":{}})", request, error), "focus_app requires target");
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
    InputStop stop;
    g_frames.start();
    _setmode(_fileno(stdin), _O_BINARY);
    std::string line;
    bool oversized = false, lost = false;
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
        lost = std::fflush(stdout) != 0;
        if (lost || quit) break;
    }
    release_held();
    g_microphone.stop();
    g_frames.stop();
    return lost ? 1 : 0;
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
    _setmode(_fileno(stdout), _O_BINARY);
    const std::vector<std::string> args = arguments();
    if (args.size() == 1 && args[0] == "--self-test") return self_test();
    if (args.size() == 1 && args[0] == "--daemon") return daemon();
    sfb::Request request;
    std::string error, op;
    if (!parse_arguments(args, request, error, op)) {
        std::printf("%s\n", sfb::rejection_json(op, error).c_str());
        return 1;
    }
    InputStop stop;
    const Reply reply = run(request);
    std::printf("%s\n", reply.json.c_str());
    return reply.ok ? 0 : 1;
}
