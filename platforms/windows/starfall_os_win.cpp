#include <windows.h>
#include <mmdeviceapi.h>
#include <shellapi.h>
#include <objidl.h>
#include <uiautomation.h>
#include <fcntl.h>
#include <io.h>
#include <algorithm>
#include <cstdio>
#include <deque>
#include <iostream>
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

template <class Use>
void grab(const RECT& area, int width, int height, Use use) {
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
    if (memory && bitmap && pixels) {
        const HGDIOBJ previous = SelectObject(memory, bitmap);
        SetStretchBltMode(memory, HALFTONE);
        SetBrushOrgEx(memory, 0, 0, nullptr);
        if (StretchBlt(memory, 0, 0, width, height, screen, area.left, area.top, area.right - area.left, area.bottom - area.top,
                       SRCCOPY | CAPTUREBLT)) {
            GdiFlush();
            use(pixels);
        }
        SelectObject(memory, previous);
    }
    if (bitmap) DeleteObject(bitmap);
    if (memory) DeleteDC(memory);
    ReleaseDC(nullptr, screen);
}

Reply capture() {
    const int screen_width = GetSystemMetrics(SM_CXSCREEN), screen_height = GetSystemMetrics(SM_CYSCREEN);
    const Reply failed{false, sfb::failure_json("failed", "screen capture failed")};
    if (screen_width <= 0 || screen_height <= 0) return failed;
    const int width = std::min(screen_width, 1920);
    const int height = std::max(1, screen_height * width / screen_width);
    std::vector<unsigned char> jpeg;
    grab({0, 0, screen_width, screen_height}, width, height, [&](void* pixels) { jpeg = encode_jpeg(width, height, pixels); });
    if (jpeg.empty()) return failed;
    return {true, sfb::frame_json(static_cast<std::uint32_t>(width), static_cast<std::uint32_t>(height),
                                  static_cast<double>(width) / screen_width, jpeg)};
}

Reply frame_hash() {
    const int x = GetSystemMetrics(SM_XVIRTUALSCREEN), y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const RECT desktop{x, y, x + GetSystemMetrics(SM_CXVIRTUALSCREEN), y + GetSystemMetrics(SM_CYVIRTUALSCREEN)};
    const HWND window = GetForegroundWindow();
    RECT frame{}, area{};
    if (!window || IsIconic(window) || !GetWindowRect(window, &frame) || !IntersectRect(&area, &frame, &desktop))
        area = {0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    std::string hash;
    grab(area, sfb::kHashWidth, sfb::kHashHeight, [&](const void* pixels) {
        hash = sfb::gray_hash(static_cast<const unsigned char*>(pixels), static_cast<std::size_t>(sfb::kHashWidth) * sfb::kHashHeight);
    });
    if (hash.empty()) return {false, sfb::failure_json("failed", "fingerprint unavailable")};
    return {true, sfb::frame_json(sfb::kHashWidth, sfb::kHashHeight, 1, std::string(), hash)};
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

INPUT key_input(WORD vk, WORD scan, DWORD flags) {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = scan;
    in.ki.dwFlags = flags;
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

std::vector<sfb::Key>::iterator held_key(const sfb::Key& key) {
    return std::find_if(g_held.begin(), g_held.end(), [&](const sfb::Key& other) { return other.vk == key.vk; });
}

bool release_held() {
    std::vector<INPUT> inputs;
    for (auto key = g_held.rbegin(); key != g_held.rend(); ++key) inputs.push_back(key_event(*key, false));
    if (!send(inputs)) return false;
    g_held.clear();
    return true;
}

Reply key_hold(const sfb::Request& r) {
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

Reply pointer(const sfb::Request& r) {
    const bool drag = r.op == sfb::Op::Drag;
    if (drag ? !on_screen(r.from) || !on_screen(r.to) : r.has_point && !on_screen(r.point))
        return outcome(r.op, false, "point is outside the desktop");
    std::vector<INPUT> inputs, release;
    if (r.has_point || drag) inputs.push_back(move_input(drag ? r.from : r.point));
    for (const auto& name : r.modifiers) {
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
        inputs = {button_input(r.button, false)};
        ok = send(inputs) && ok;
    } else {
        ok = send(inputs);
    }
    ok = send(release) && ok;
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
    case sfb::Op::FrameHash: return frame_hash();
    case sfb::Op::Click:
    case sfb::Op::MoveCursor:
    case sfb::Op::Drag:
    case sfb::Op::Scroll: return pointer(r);
    case sfb::Op::TypeText: return type_text(r);
    case sfb::Op::Paste: return paste(r);
    case sfb::Op::KeyCombo: return key_combo(r);
    case sfb::Op::OpenApp: return open_app(r);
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
        const bool lost = std::fflush(stdout) != 0;
        if (lost || quit) {
            release_held();
            return lost ? 1 : 0;
        }
    }
    release_held();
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
    const Reply reply = run(request);
    std::printf("%s\n", reply.json.c_str());
    return reply.ok ? 0 : 1;
}
