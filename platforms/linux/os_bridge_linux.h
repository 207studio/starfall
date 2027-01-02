#pragma once
#include <cmath>
#include <istream>
#include <map>
#include <ostream>
#include <set>

#include "core.h"

namespace sfl {
namespace os {

constexpr std::size_t kMaxRequest = 1u << 20;
constexpr double kMaxCoordinate = 1000000;
constexpr int kMaxScroll = 100000;
constexpr int kScrollNotch = 100;
constexpr int kScrollBurst = 50;
constexpr std::size_t kMaxText = 20000;
constexpr std::size_t kMaxKeys = 16;
constexpr int kDesktopLaunchMs = 2000;
constexpr int kBinaryLaunchMs = 400;
constexpr std::size_t kMaxNodes = 200;
constexpr int kMaxDepth = 12;
constexpr std::size_t kMaxActions = 8;
constexpr std::size_t kMaxNodeId = 128;
constexpr const char* kPureWayland = "Wayland session without XWayland is not supported";
constexpr const char* kPureWaylandNote =
    "Wayland session without XWayland DISPLAY is not supported; enable XWayland or run under X11";

enum class Op {
    Permissions, Observe, CursorPos, ElementAt, OpenUrl, AudioCaps, Click, MoveCursor, Drag, Scroll,
    TypeText, Paste, KeyCombo, KeyHold, OpenApp, Capture, FrameHash, StopStream, ResetInput, Quit
};

static const char* const kOps[] = {"permissions", "observe",    "cursor_pos", "element_at",  "open_url",
                                   "audio_caps",  "click",      "move_cursor", "drag",       "scroll",
                                   "type_text",   "paste",      "key_combo",  "key_hold",    "open_app",
                                   "capture",     "frame_hash", "stop_stream", "reset_input", "quit"};

struct Request {
    Op op = Op::Permissions;
    int x = 0, y = 0, to_x = 0, to_y = 0, dx = 0, dy = 0, clicks = 1;
    bool has_point = false, submit = false, down = false;
    std::string button = "1";
    std::string url, text, app_name;
    std::vector<std::string> keys, modifiers;
};

struct Reply {
    bool ok = true;
    bool quit = false;
    std::string json;
};

struct Output {
    bool ok = false;
    std::string text;
};

struct Host {
    Env env;
    std::function<Output(const std::vector<std::string>&)> run;
    std::function<bool(const std::vector<std::string>&, const std::string&)> run_stdin;
    std::function<bool(const std::vector<std::string>&, int)> launch;
    std::function<bool(const std::string&)> has_tool;
    std::function<Output(const std::string&)> grab;
    std::function<bool(const std::string&)> open;
    std::function<std::string(long)> process_name;
    std::function<std::int64_t()> now_ms;
};

inline std::size_t utf8_length(const std::string& s, std::size_t i) {
    const auto byte = [&](std::size_t n) { return static_cast<unsigned char>(s[n]); };
    const unsigned char first = byte(i);
    if (first < 0x80) return 1;
    const std::size_t length = first >= 0xC2 && first <= 0xDF   ? 2
                               : first >= 0xE0 && first <= 0xEF ? 3
                               : first >= 0xF0 && first <= 0xF4 ? 4
                                                                : 0;
    if (!length || s.size() - i < length) return 0;
    for (std::size_t n = 1; n < length; ++n)
        if ((byte(i + n) & 0xC0) != 0x80) return 0;
    const unsigned char second = byte(i + 1);
    if ((first == 0xE0 && second < 0xA0) || (first == 0xED && second > 0x9F) || (first == 0xF0 && second < 0x90) ||
        (first == 0xF4 && second > 0x8F))
        return 0;
    return length;
}

inline std::string quote(const std::string& value) {
    static const char* const hex = "0123456789abcdef";
    std::string out = "\"";
    for (std::size_t i = 0; i < value.size();) {
        const auto c = static_cast<unsigned char>(value[i]);
        const std::size_t length = utf8_length(value, i);
        if (!length) {
            out += "\\ufffd";
            ++i;
            continue;
        }
        if (c == '"' || c == '\\') {
            out += '\\';
            out += static_cast<char>(c);
        } else if (c < 0x20) {
            out += "\\u00";
            out += hex[c >> 4];
            out += hex[c & 15];
        } else {
            out.append(value, i, length);
        }
        i += length;
    }
    return out + "\"";
}

inline const char* boolean(bool value) { return value ? "true" : "false"; }

inline bool web_url(const std::string& url) {
    Url parsed;
    return url.find_first_of("<>") == std::string::npos && parse_http_url(url, parsed) && parsed.host.front() != ':';
}

inline Reply failure(const char* error, const std::string& detail) {
    return {false, false, std::string("{\"ok\":false,\"error\":\"") + error + "\",\"detail\":" + quote(detail) + "}"};
}

inline Reply outcome(bool ok, const char* rung, const std::string& detail) {
    return {ok, false,
            std::string("{\"ok\":") + boolean(ok) + ",\"rung\":\"" + rung + "\",\"detail\":" + quote(detail) + "}"};
}

inline bool coordinate(const Json& args, const char* key, int& out) {
    const Json* found = args.get(key);
    if (!found || found->type != Json::Number) return false;
    const double value = std::strtod(found->text.c_str(), nullptr);
    if (!(std::fabs(value) <= kMaxCoordinate)) return false;
    out = static_cast<int>(std::lround(value));
    return true;
}

inline bool given(const Json& args, const char* key) {
    const Json* found = args.get(key);
    return found && found->type != Json::Null;
}

inline bool optional_point(const Json& args, Request& out) {
    const bool nested = given(args, "point");
    const Json& from = nested ? *args.get("point") : args;
    if (!nested && !given(args, "x") && !given(args, "y")) return true;
    out.has_point = from.type == Json::Object && coordinate(from, "x", out.x) && coordinate(from, "y", out.y);
    return out.has_point;
}

struct Key {
    const char* name;
    const char* symbol;
};

inline bool is_modifier(const std::string& symbol) {
    return detail::one_of(symbol, {"ctrl", "alt", "shift", "super"});
}

inline std::string key_symbol(const std::string& name) {
    static const Key named[] = {
        {"ctrl", "ctrl"}, {"control", "ctrl"}, {"cmd", "ctrl"}, {"command", "ctrl"}, {"meta", "ctrl"},
        {"alt", "alt"}, {"option", "alt"}, {"shift", "shift"}, {"super", "super"}, {"win", "super"},
        {"enter", "Return"}, {"return", "Return"}, {"tab", "Tab"}, {"escape", "Escape"}, {"esc", "Escape"},
        {"backspace", "BackSpace"}, {"del", "Delete"}, {"delete", "Delete"}, {"insert", "Insert"}, {"space", "space"},
        {"left", "Left"}, {"up", "Up"}, {"right", "Right"}, {"down", "Down"}, {"home", "Home"}, {"end", "End"},
        {"pageup", "Prior"}, {"page_up", "Prior"}, {"pagedown", "Next"}, {"page_down", "Next"}, {"menu", "Menu"},
        {"printscreen", "Print"}, {"print", "Print"}, {"capslock", "Caps_Lock"},
        {";", "semicolon"}, {"=", "equal"}, {",", "comma"}, {"-", "minus"}, {".", "period"}, {"/", "slash"},
        {"`", "grave"}, {"[", "bracketleft"}, {"\\", "backslash"}, {"]", "bracketright"}, {"'", "apostrophe"}, {"+", "plus"},
        {"mute", "XF86AudioMute"}, {"volume_up", "XF86AudioRaiseVolume"}, {"volume_down", "XF86AudioLowerVolume"},
        {"play_pause", "XF86AudioPlay"}, {"media_next", "XF86AudioNext"}, {"media_previous", "XF86AudioPrev"}};
    const std::string key = lower(name);
    for (const auto& entry : named)
        if (key == entry.name || (std::string(entry.symbol).compare(0, 4, "XF86") == 0 && key == lower(entry.symbol)))
            return entry.symbol;
    if (key.size() == 1 && ((key[0] >= 'a' && key[0] <= 'z') || (key[0] >= '0' && key[0] <= '9'))) return key;
    for (int n = 1; n <= 12; ++n)
        if (key == "f" + std::to_string(n)) return "F" + std::to_string(n);
    return "";
}

inline bool add_key(const std::string& symbol, std::vector<std::string>& out) {
    if (symbol.empty()) return false;
    for (const auto& held : out)
        if (held == symbol) return true;
    out.push_back(symbol);
    return true;
}

inline bool read_keys(const Json* list, std::vector<std::string>& modifiers, std::vector<std::string>* keys) {
    if (!list || list->type != Json::Array || list->items.size() > kMaxKeys) return false;
    for (const auto& item : list->items) {
        if (item.type != Json::String) return false;
        const std::string name = lower(item.text);
        if (keys && (name == "browser_back" || name == "browser_forward")) {
            add_key("alt", modifiers);
            add_key(name == "browser_back" ? "Left" : "Right", *keys);
            continue;
        }
        const std::string symbol = key_symbol(name);
        if (!keys && !is_modifier(symbol)) return false;
        if (!add_key(symbol, is_modifier(symbol) ? modifiers : *keys)) return false;
    }
    return true;
}

inline bool typeable(const std::string& text) {
    if (text.size() > kMaxText) return false;
    for (std::size_t i = 0; i < text.size();) {
        const std::size_t length = utf8_length(text, i);
        if (!length || !text[i]) return false;
        i += length;
    }
    return true;
}

inline const char* rung_of(Op op) {
    if (op == Op::OpenUrl) return "browser";
    return op == Op::OpenApp ? "post_to_pid" : "hid_coordinate";
}

inline const char* read_args(const Json& args, Request& out) {
    const auto button = [&] {
        if (!given(args, "button")) return true;
        const std::string name = args.get("button")->type == Json::String ? args.get("button")->text : "";
        out.button = name == "left" ? "1" : name == "middle" ? "2" : name == "right" ? "3" : "";
        return !out.button.empty();
    };
    const auto flag = [&](const char* key, bool& into) {
        const Json* found = args.get(key);
        into = found && found->type == Json::Bool && found->flag;
        return found && found->type == Json::Bool;
    };
    const auto delta = [&](const char* key, int& into) {
        return !given(args, key) || (coordinate(args, key, into) && into >= -kMaxScroll && into <= kMaxScroll);
    };
    const char* const bad_button = "button must be left, right or middle";
    if (given(args, "modifiers") && (out.op == Op::Click || out.op == Op::Drag || out.op == Op::Scroll) &&
        !read_keys(args.get("modifiers"), out.modifiers, nullptr))
        return "modifiers must be a list of ctrl, alt, shift, super or cmd";
    switch (out.op) {
    case Op::Click:
        if (!optional_point(args, out) || !out.has_point) return "x and y required";
        if (!button()) return bad_button;
        if (given(args, "clicks") && !detail::number(args.get("clicks"), 1, 3, out.clicks)) return "clicks must be 1, 2 or 3";
        return nullptr;
    case Op::MoveCursor: return optional_point(args, out) && out.has_point ? nullptr : "x and y required";
    case Op::Drag:
        if (!coordinate(args, "from_x", out.x) || !coordinate(args, "from_y", out.y) ||
            !coordinate(args, "to_x", out.to_x) || !coordinate(args, "to_y", out.to_y))
            return "from_x, from_y, to_x and to_y required";
        return button() ? nullptr : bad_button;
    case Op::Scroll:
        if (!delta("dx", out.dx) || !delta("dy", out.dy)) return "dx and dy must be numbers within 100000";
        return optional_point(args, out) ? nullptr : "x and y must both be numbers, or both omitted";
    case Op::TypeText:
        if (!detail::text(args, "text", out.text, true) || !typeable(out.text))
            return "text must be UTF-8 without NUL, at most 20000 bytes";
        return !given(args, "submit") || flag("submit", out.submit) ? nullptr : "submit must be a boolean";
    case Op::Paste: return detail::text(args, "text", out.text, true) ? nullptr : "missing string: text";
    case Op::KeyCombo:
        return read_keys(args.get("keys"), out.modifiers, &out.keys) && out.modifiers.size() + out.keys.size() > 0
                   ? nullptr
                   : "keys must be a list of 1 to 16 known key names";
    case Op::KeyHold: {
        std::string name;
        if (!detail::text(args, "key", name, true) || !add_key(key_symbol(name), out.keys))
            return "key must be a known key name";
        return flag("down", out.down) ? nullptr : "down must be a boolean";
    }
    case Op::OpenApp: return detail::text(args, "app_name", out.app_name, true) ? nullptr : "missing string: app_name";
    case Op::OpenUrl: return detail::text(args, "url", out.url, true) ? nullptr : "missing string: url";
    default: return nullptr;
    }
}

inline bool build_request(const std::string& name, const Json& args, Request& out, Reply& rejected) {
    out = Request();
    std::size_t index = 0;
    const std::size_t count = sizeof(kOps) / sizeof(kOps[0]);
    while (index < count && name != kOps[index]) ++index;
    if (index == count) {
        rejected = failure("unknown_op", "unknown op: " + name);
        return false;
    }
    out.op = static_cast<Op>(index);
    if (args.type != Json::Object) {
        rejected = failure("invalid_request", "args must be an object");
        return false;
    }
    if (out.op == Op::ElementAt && !optional_point(args, out)) {
        rejected = failure("invalid_request", "x and y must both be numbers, or both omitted");
        return false;
    }
    if (const char* error = read_args(args, out)) {
        rejected = outcome(false, rung_of(out.op), std::string("invalid arguments: ") + error);
        return false;
    }
    return true;
}

inline bool parse_request(const std::string& line, Request& out, Reply& rejected) {
    Json root;
    if (line.size() > kMaxRequest || !JsonReader(line).document(root) || root.type != Json::Object) {
        rejected = failure("invalid_request", "request is not a JSON object");
        return false;
    }
    const Json* op = root.get("op");
    if (!op || op->type != Json::String || op->text.empty()) {
        rejected = failure("invalid_request", "missing string: op");
        return false;
    }
    Json args;
    args.type = Json::Object;
    const Json* given = root.get("args");
    if (given && given->type != Json::Null) args = *given;
    return build_request(op->text, args, out, rejected);
}

inline bool integer(const std::string& text, long& out) {
    char* end = nullptr;
    const long value = std::strtol(text.c_str(), &end, 10);
    if (end == text.c_str() || (*end && *end != '\n' && *end != ' ')) return false;
    out = value;
    return true;
}

inline bool shell_value(const std::string& text, const std::string& key, long& out) {
    const std::string lines = "\n" + text;
    const std::string mark = "\n" + key + "=";
    const std::size_t at = lines.find(mark);
    return at != std::string::npos && integer(lines.substr(at + mark.size()), out);
}

inline std::string first_line(const std::string& text) { return text.substr(0, text.find('\n')); }

struct Window {
    long x = 0, y = 0, w = 0, h = 0, pid = 0;
    std::string id, title, app;
};

inline bool pure_wayland(const Host& host) {
    return !host.env("WAYLAND_DISPLAY").empty() && host.env("DISPLAY").empty();
}

inline bool x11(const Host& host) { return !host.env("DISPLAY").empty(); }

inline bool xwayland(const Host& host) { return x11(host) && detect_session(host.env) == Session::Wayland; }

inline bool x11_reachable(const Host& host) { return x11(host) && host.run({"xdotool", "getdisplaygeometry"}).ok; }

inline bool display_size(const Host& host, long& width, long& height) {
    const Output screen = host.run({"xdotool", "getdisplaygeometry"});
    const std::size_t gap = screen.text.find(' ');
    return screen.ok && gap != std::string::npos && integer(screen.text, width) &&
           integer(screen.text.substr(gap + 1), height) && width > 0 && height > 0;
}

inline Reply no_x11(const Host& host) {
    return failure("unsupported",
                   pure_wayland(host) ? kPureWayland : "desktop access needs a reachable X11 display and xdotool");
}

inline bool parse_chained_window(const Host& host, const std::string& text, Window& out) {
    long id = 0;
    if (!shell_value(text, "WINDOW", id) || id <= 0 || !shell_value(text, "X", out.x) ||
        !shell_value(text, "Y", out.y) || !shell_value(text, "WIDTH", out.w) ||
        !shell_value(text, "HEIGHT", out.h) || out.w < 0 || out.h < 0)
        return false;
    const std::string lines = "\n" + text;
    const std::size_t screen = lines.find("\nSCREEN=");
    if (screen == std::string::npos) return false;
    const std::size_t after_screen = lines.find('\n', screen + 1);
    if (after_screen == std::string::npos) return false;
    const std::string tail = lines.substr(after_screen + 1);
    long pid = 0;
    if (!integer(tail, pid) || pid <= 0) return false;
    out.id = std::to_string(id);
    out.pid = pid;
    out.app = host.process_name(out.pid);
    const std::size_t nl = tail.find('\n');
    if (nl != std::string::npos) out.title = first_line(tail.substr(nl + 1));
    return true;
}

inline bool active_window(const Host& host, Window& out) {
    const Output chained = host.run(
        {"xdotool", "getactivewindow", "getwindowgeometry", "--shell", "getwindowpid", "getwindowname"});
    if (chained.ok && parse_chained_window(host, chained.text, out)) return true;
    const Output active = host.run({"xdotool", "getactivewindow"});
    long id = 0;
    if (!active.ok || !integer(active.text, id) || id <= 0) return false;
    out.id = std::to_string(id);
    const Output geometry = host.run({"xdotool", "getwindowgeometry", "--shell", out.id});
    if (!geometry.ok || !shell_value(geometry.text, "X", out.x) || !shell_value(geometry.text, "Y", out.y) ||
        !shell_value(geometry.text, "WIDTH", out.w) || !shell_value(geometry.text, "HEIGHT", out.h) || out.w < 0 ||
        out.h < 0)
        return false;
    const Output title = host.run({"xdotool", "getwindowname", out.id});
    if (title.ok) out.title = first_line(title.text);
    const Output pid = host.run({"xdotool", "getwindowpid", out.id});
    if (pid.ok && integer(pid.text, out.pid) && out.pid > 0)
        out.app = host.process_name(out.pid);
    else
        out.pid = 0;
    return true;
}

inline std::string bounds_json(const Window& w) {
    return "{\"x\":" + std::to_string(w.x) + ",\"y\":" + std::to_string(w.y) + ",\"w\":" + std::to_string(w.w) +
           ",\"h\":" + std::to_string(w.h) + "}";
}

struct Node {
    std::string id, parent_id, role = "unknown", title, value;
    bool has_value = false, enabled = false, focused = false, secure = true;
    Window area;
    int depth = 1;
    std::vector<std::string> actions;
};

static const char* const kAtspiScript = R"PY(import collections, json, os, sys, threading
rows = []
gate = threading.Lock()
def finish():
    gate.acquire()
    try:
        data = "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in list(rows))
        sys.stdout.buffer.write(data.encode("utf-8", "replace"))
        sys.stdout.buffer.flush()
    finally:
        os._exit(0)
timer = threading.Timer(1.4, finish)
timer.daemon = True
timer.start()
import pyatspi
from gi.repository import Atspi
pid, title, limit, deepest = int(sys.argv[1]), sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
State = Atspi.StateType
protected = getattr(pyatspi, "STATE_PROTECTED", None)
def attempt(call, fallback=None):
    try:
        return call()
    except Exception:
        return fallback
def children(node, most):
    for index in range(min(attempt(node.get_child_count, 0), most)):
        child = attempt(lambda: node.get_child_at_index(index))
        if child is not None:
            yield index, child
CONTAINERS = frozenset((
    "panel", "filler", "grouping", "group", "section", "form", "landmark", "article",
    "split pane", "layered pane", "root pane", "glass pane", "option pane",
    "scroll pane", "scroll area", "viewport", "tool bar", "toolbar", "menu bar",
    "status bar", "page tab list", "frame", "window", "dialog", "document frame", "document web"
))
def find_window():
    desktop = pyatspi.Registry.getDesktop(0)
    apps = []
    owned_windows = []
    owned_active = None
    owned_named = None
    for _, app in children(desktop, 256):
        if pid > 0 and attempt(app.get_process_id, 0) == pid:
            for _, w in children(app, 64):
                owned_windows.append(w)
                is_active = attempt(lambda: w.get_state_set().contains(State.ACTIVE), False)
                is_named = attempt(w.get_name, "") == title
                if is_active and is_named:
                    return w
                if is_active and owned_active is None:
                    owned_active = w
                if is_named and owned_named is None:
                    owned_named = w
            if owned_active is not None:
                return owned_active
            if owned_named is not None:
                return owned_named
        else:
            apps.append(app)
    if owned_windows:
        return owned_windows[0] if len(owned_windows) == 1 else None
    active = []
    for app in apps:
        for _, w in children(app, 64):
            is_active = attempt(lambda: w.get_state_set().contains(State.ACTIVE), False)
            if is_active and attempt(w.get_name, "") == title:
                return w
            if is_active:
                active.append(w)
    return active[0] if pid <= 0 and len(active) == 1 else None
def describe(node, key, parent, depth):
    states = node.get_state_set()
    if not states.contains(State.SHOWING):
        return None
    role = (node.get_role_name() or "").lower()
    secure = "password" in role or node.get_role() == Atspi.Role.PASSWORD_TEXT
    secure = secure or (protected is not None and states.contains(protected))
    area = attempt(lambda: node.get_component_iface().get_extents(Atspi.CoordType.SCREEN))
    row = {"id": key, "parent_id": parent, "depth": depth, "role": role, "title": "", "actions": [],
           "bounds": {"x": area.x, "y": area.y, "w": area.width, "h": area.height} if area else {},
           "enabled": states.contains(State.ENABLED) or states.contains(State.SENSITIVE),
           "focused": states.contains(State.FOCUSED), "secure": secure}
    if secure:
        return row
    row["title"] = (node.get_name() or node.get_description() or "")[:200]
    if role in ("entry", "text"):
        hints = attempt(node.get_attributes) or {}
        if "search" in hints.get("xml-roles", "") + hints.get("text-input-type", ""):
            row["role"] = "search box"
        elif states.contains(State.MULTI_LINE):
            row["role"] = "text area"
    if role not in CONTAINERS or states.contains(State.EDITABLE):
        text = attempt(node.get_text_iface)
        number = None if text else attempt(node.get_value_iface)
        if text:
            size = min(attempt(lambda: Atspi.Text.get_character_count(text), 0), 1000)
            value = (attempt(lambda: Atspi.Text.get_text(text, 0, size)) or "").replace("\ufffc", "")
            if states.contains(State.EDITABLE) or value not in ("", row["title"]):
                row["value"] = value
        elif number:
            value = attempt(lambda: Atspi.Value.get_current_value(number))
            if value is not None:
                row["value"] = "%g" % value
        action = attempt(node.get_action_iface)
        if action:
            count = min(attempt(lambda: Atspi.Action.get_n_actions(action), 0), 8)
            names = [attempt(lambda: Atspi.Action.get_action_name(action, n)) for n in range(count)]
            row["actions"] = [name[:64] for name in names if name]
    return row
def walk():
    attempt(lambda: Atspi.set_timeout(300, 300))
    window = find_window()
    queue = collections.deque([(window, "", 0)] if window else [])
    while queue:
        parent, path, depth = queue.popleft()
        for index, child in children(parent, 400):
            key = path + "." + str(index) if path else str(index)
            row = attempt(lambda: describe(child, key, path, depth + 1))
            if row is None:
                continue
            rows.append(row)
            if len(rows) >= limit:
                return
            if not row["secure"] and depth + 1 < deepest:
                queue.append((child, key, depth + 1))
walk()
finish()
)PY";

inline std::vector<std::string> atspi_command(const Window& window) {
    return {"python3", "-I", "-c", kAtspiScript, std::to_string(window.pid), window.title,
            std::to_string(kMaxNodes - 1), std::to_string(kMaxDepth)};
}

inline const char* atspi_role(const std::string& name) {
    std::string role = lower(name);
    for (char& c : role)
        if (c == '_' || c == '-') c = ' ';
    const auto is = [&](std::initializer_list<const char*> names) { return detail::one_of(role, names); };
    if (role.find("password") != std::string::npos) return "text_field";
    if (is({"window", "frame", "internal frame"})) return "window";
    if (is({"dialog", "alert", "file chooser", "color chooser", "font chooser"})) return "dialog";
    if (is({"button", "push button", "toggle button", "push button menu"})) return "button";
    if (is({"text field", "text", "entry", "spin button", "date editor"})) return "text_field";
    if (is({"text area", "terminal"})) return "text_area";
    if (is({"search field", "search box", "searchbox"})) return "search_field";
    if (is({"link"})) return "link";
    if (is({"menu item", "menu", "check menu item", "radio menu item", "tearoff menu item"})) return "menu_item";
    if (is({"tab", "page tab"})) return "tab";
    if (is({"check box", "switch"})) return "check_box";
    if (is({"radio button"})) return "radio_button";
    if (is({"combo box", "autocomplete"})) return "combo_box";
    if (is({"list", "list box", "table", "tree", "tree table"})) return "list";
    if (is({"list item", "table cell", "table row", "tree item"})) return "list_item";
    if (is({"static text", "static", "label", "heading", "paragraph", "caption"})) return "static_text";
    if (is({"image", "icon", "image map"})) return "image";
    if (is({"scroll area", "scroll pane", "viewport"})) return "scroll_area";
    if (is({"toolbar", "tool bar"})) return "toolbar";
    if (is({"group", "grouping", "panel", "filler", "form", "section", "article", "landmark", "split pane", "layered pane",
            "root pane", "glass pane", "option pane", "page tab list", "menu bar", "popup menu", "status bar", "document frame",
            "document web", "document text", "document email", "document spreadsheet", "document presentation"}))
        return "group";
    return "unknown";
}

inline long clamped(const Json* json, double low, double high) {
    if (!json || json->type != Json::Number) return 0;
    const double value = std::strtod(json->text.c_str(), nullptr);
    return std::lround(value < low ? low : value > high ? high : value);
}

inline bool parse_node(const std::string& line, Node& out) {
    Json json;
    if (!JsonReader(line).document(json) || json.type != Json::Object || !detail::text(json, "id", out.id, true) ||
        out.id.empty() || out.id.size() > kMaxNodeId)
        return false;
    const auto text = [&](const char* key) {
        const Json* found = json.get(key);
        return found && found->type == Json::String ? found->text : std::string();
    };
    const auto is = [&](const char* key, bool wanted) {
        const Json* found = json.get(key);
        return found && found->type == Json::Bool && found->flag == wanted;
    };
    const std::string role = text("role");
    out.parent_id = text("parent_id");
    out.role = atspi_role(role);
    out.secure = !is("secure", false) || lower(role).find("password") != std::string::npos;
    out.enabled = is("enabled", true);
    out.focused = is("focused", true);
    out.depth = static_cast<int>(clamped(json.get("depth"), 1, kMaxDepth));
    if (out.depth < 1) out.depth = 1;
    if (const Json* bounds = json.get("bounds")) {
        out.area.x = clamped(bounds->get("x"), -kMaxCoordinate, kMaxCoordinate);
        out.area.y = clamped(bounds->get("y"), -kMaxCoordinate, kMaxCoordinate);
        out.area.w = clamped(bounds->get("w"), 0, kMaxCoordinate);
        out.area.h = clamped(bounds->get("h"), 0, kMaxCoordinate);
    }
    if (out.secure) return true;
    out.title = text("title");
    out.value = text("value");
    out.has_value = json.get("value") && json.get("value")->type == Json::String;
    if (const Json* actions = json.get("actions"))
        for (const auto& action : actions->items)
            if (action.type == Json::String && out.actions.size() < kMaxActions) out.actions.push_back(action.text);
    return true;
}

inline std::vector<Node> atspi_nodes(const std::string& text) {
    std::vector<Node> parsed;
    std::map<std::string, std::string> parents;
    std::set<std::string> hidden;
    for (std::size_t start = 0; start < text.size();) {
        std::size_t end = text.find('\n', start);
        if (end == std::string::npos) end = text.size();
        Node node;
        const bool usable = parse_node(text.substr(start, end - start), node);
        start = end + 1;
        if (!usable) continue;
        if (node.secure) hidden.insert(node.id);
        if (parents.emplace(node.id, node.parent_id).second) parsed.push_back(node);
    }
    const auto concealed = [&](const Node& node) {
        std::string id = node.parent_id;
        for (int hops = 0; hops <= kMaxDepth; ++hops) {
            if (hidden.count(id)) return true;
            const auto parent = parents.find(id);
            if (parent == parents.end()) return false;
            id = parent->second;
        }
        return true;
    };
    std::vector<Node> kept;
    std::set<std::string> ids;
    for (auto& node : parsed) {
        if (kept.size() + 1 >= kMaxNodes) break;
        if (concealed(node)) continue;
        if (hidden.count(node.id)) {
            node.secure = true;
            node.title.clear();
            node.actions.clear();
        }
        if (!ids.count(node.parent_id)) node.parent_id.clear();
        ids.insert(node.id);
        kept.push_back(node);
    }
    return kept;
}

inline std::string node_json(const Window& w, bool focused) {
    return "{\"id\":" + quote("x11:" + w.id) + ",\"role\":\"window\",\"title\":" + quote(w.title) +
           ",\"bounds\":" + bounds_json(w) + ",\"enabled\":true,\"focused\":" + boolean(focused) +
           ",\"secure\":false,\"actions\":[],\"depth\":0}";
}

inline std::string node_json(const Node& n, const Window& root) {
    const std::string prefix = "atspi:" + root.id + ":";
    std::string actions;
    if (!n.secure)
        for (const auto& action : n.actions) actions += (actions.empty() ? "" : ",") + quote(action);
    return "{\"id\":" + quote(prefix + n.id) + ",\"role\":\"" + n.role + "\",\"title\":" + quote(n.secure ? "" : n.title) +
           (n.has_value && !n.secure ? ",\"value\":" + quote(n.value) : "") + ",\"bounds\":" + bounds_json(n.area) +
           ",\"enabled\":" + boolean(n.enabled) + ",\"focused\":" + boolean(n.focused) + ",\"secure\":" + boolean(n.secure) +
           ",\"actions\":[" + actions + "],\"depth\":" + std::to_string(n.depth) +
           ",\"parent_id\":" + quote(n.parent_id.empty() ? "x11:" + root.id : prefix + n.parent_id) + "}";
}

inline std::string nodes_json(const Window& root, const std::vector<Node>& nodes) {
    bool inner = false;
    std::string rest;
    for (const auto& node : nodes) {
        inner = inner || node.focused;
        rest += "," + node_json(node, root);
    }
    return "[" + node_json(root, !inner) + rest + "]";
}

inline std::string content_hash(const std::string& data) {
    std::uint64_t hash = 14695981039346656037ull;
    for (const char c : data) hash = (hash ^ static_cast<unsigned char>(c)) * 1099511628211ull;
    std::string out(16, '0');
    for (int i = 15; i >= 0; --i, hash >>= 4) out[static_cast<std::size_t>(i)] = "0123456789abcdef"[hash & 15];
    return out;
}

inline Reply observe(const Host& host) {
    if (!x11(host)) return no_x11(host);
    long width = 0, height = 0;
    if (!display_size(host, width, height)) return no_x11(host);
    Window window;
    if (!active_window(host, window)) return failure("target_not_found", "no active window");
    const std::string w = std::to_string(width), h = std::to_string(height);
    const Output walked = host.run(atspi_command(window));
    const std::string nodes = nodes_json(window, walked.ok ? atspi_nodes(walked.text) : std::vector<Node>());
    const std::string seed = window.app + '\n' + window.title + '\n' + nodes;
    return {true, false,
            "{\"seq\":0,\"timestamp_ms\":" + std::to_string(host.now_ms()) + ",\"app_name\":" + quote(window.app) +
                ",\"app_pid\":" + std::to_string(window.pid) + ",\"window_id\":" + window.id + ",\"window_title\":" + quote(window.title) +
                ",\"window_bounds\":" + bounds_json(window) + ",\"display\":{\"id\":0,\"width_px\":" + w +
                ",\"height_px\":" + h + ",\"width_pt\":" + w + ".0,\"height_pt\":" + h +
                ".0,\"scale_factor\":1.0,\"origin_x\":0,\"origin_y\":0},\"nodes\":" + nodes + ",\"content_hash\":\"" +
                content_hash(seed) + "\"}"};
}

inline bool pointer(const Host& host, long& x, long& y) {
    const Output location = host.run({"xdotool", "getmouselocation", "--shell"});
    return location.ok && shell_value(location.text, "X", x) && shell_value(location.text, "Y", y);
}

inline Reply cursor_pos(const Host& host) {
    long x = 0, y = 0;
    if (!x11(host) || !pointer(host, x, y)) return no_x11(host);
    return {true, false, "{\"x\":" + std::to_string(x) + ",\"y\":" + std::to_string(y) + "}"};
}

inline Reply element_at(const Host& host, const Request& request) {
    if (!x11_reachable(host)) return no_x11(host);
    long x = request.x, y = request.y;
    if (!request.has_point && !pointer(host, x, y)) return failure("failed", "cursor position unavailable");
    Window window;
    if (!active_window(host, window) || x < window.x || y < window.y || x - window.x >= window.w ||
        y - window.y >= window.h)
        return failure("target_not_found", "no active window at that point");
    return {true, false,
            "{\"app_name\":" + quote(window.app) + ",\"window_id\":" + window.id + ",\"window_title\":" + quote(window.title) +
                ",\"role\":\"window\",\"title\":" + quote(window.title) +
                ",\"value\":\"\",\"bounds\":" + bounds_json(window) + ",\"secure\":false}"};
}

inline std::vector<std::string> capture_command(const std::string& tool, const std::string& path) {
    if (tool == "import") return {"import", "-silent", "-window", "root", "-quality", "80", "jpeg:" + path};
    return {"scrot", "-q", "80", path};
}

inline std::vector<std::string> hash_command(const std::string& tool) {
    if (tool == "import") return {"import", "-silent", "-window", "root", "-resize", "48x30!", "-depth", "8", "gray:-"};
    return {};
}

inline std::vector<std::string> capture_tools(const Host& host) {
    std::vector<std::string> found;
    for (const char* tool : {"import", "scrot"})
        if (host.has_tool(tool)) found.push_back(tool);
    return found;
}

inline bool pyatspi_ready(const Host& host) {
    return host.has_tool("python3") && host.run({"python3", "-I", "-c", "import pyatspi"}).ok;
}

inline std::string permission_note(const Host& host, bool reachable, bool tree, bool frames) {
    if (pure_wayland(host)) return kPureWaylandNote;
    if (!x11(host)) return "No X11 display; set DISPLAY or run inside an X11 session";
    if (!reachable)
        return host.has_tool("xdotool") ? "xdotool cannot reach the X11 display; check DISPLAY and XAUTHORITY"
                                        : "Desktop access needs xdotool in PATH; install xdotool";
    std::string note = xwayland(host) ? "XWayland session: only X11 apps are visible and accept input"
                                      : "X11 access and input via xdotool";
    note += tree ? "; element tree via AT-SPI2"
                 : "; window-level only, install python3 and python3-pyatspi for the element tree";
    if (xwayland(host)) return note + "; screen capture needs an X11 session";
    return frames ? note : note + "; install ImageMagick or scrot for screen capture";
}

inline Reply permissions(const Host& host) {
    const bool reachable = x11_reachable(host);
    const bool frames = reachable && !xwayland(host) && !capture_tools(host).empty();
    const bool tree = reachable && pyatspi_ready(host);
    return {true, false,
            std::string("{\"accessibility\":") + boolean(reachable) + ",\"automation\":" + boolean(reachable) +
                ",\"screen_recording\":" + boolean(frames) + ",\"input_monitoring\":" + boolean(reachable) +
                ",\"note\":" + quote(permission_note(host, reachable, tree, frames)) + "}"};
}

inline Reply audio_caps(const Host& host) {
    bool mic = false, loopback = false;
    const Output sources = host.run({"pactl", "list", "short", "sources"});
    for (std::size_t start = 0; sources.ok && start < sources.text.size();) {
        std::size_t end = sources.text.find('\n', start);
        if (end == std::string::npos) end = sources.text.size();
        const std::string line = sources.text.substr(start, end - start);
        start = end + 1;
        const std::size_t tab = line.find('\t');
        if (tab == std::string::npos) continue;
        const std::string name = line.substr(tab + 1, line.find('\t', tab + 1) - tab - 1);
        if (name.size() >= 8 && name.compare(name.size() - 8, 8, ".monitor") == 0)
            loopback = true;
        else if (!name.empty())
            mic = true;
    }
    return {true, false,
            std::string("{\"mic_available\":") + boolean(mic) + ",\"loopback_available\":" + boolean(loopback) +
                ",\"local_stt_ready\":false,\"note\":\"PulseAudio/PipeWire sources via pactl; local speech-to-text "
                "is not bundled\"}"};
}

inline Reply open_url(const Host& host, const std::string& url) {
    if (!web_url(url)) return outcome(false, "browser", "blocked: only http and https URLs are allowed");
    const bool ok = host.open(url);
    return outcome(ok, "browser", ok ? "opened " + url : "no handler opened the URL");
}

inline std::string base64(const std::string& data) {
    static const char* const table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    out.reserve((data.size() + 2) / 3 * 4);
    for (std::size_t i = 0; i < data.size(); i += 3) {
        std::uint32_t chunk = 0;
        for (std::size_t n = 0; n < 3; ++n)
            chunk = (chunk << 8) | (i + n < data.size() ? static_cast<unsigned char>(data[i + n]) : 0u);
        for (std::size_t n = 0; n < 4; ++n) out += i + n <= data.size() ? table[(chunk >> (18 - 6 * n)) & 63] : '=';
    }
    return out;
}

inline Reply frame(const Host& host, bool pixels) {
    if (!x11(host)) return no_x11(host);
    long width = 0, height = 0;
    if (!display_size(host, width, height)) return no_x11(host);
    if (xwayland(host)) return failure("unsupported", "screen capture needs an X11 session; XWayland cannot see the desktop");
    const std::vector<std::string> tools = capture_tools(host);
    if (tools.empty()) return failure("unsupported", "screen capture needs ImageMagick import or scrot in PATH");
    for (const auto& tool : tools) {
        if (!pixels) {
            const std::vector<std::string> cmd = hash_command(tool);
            if (!cmd.empty()) {
                const Output gray = host.run(cmd);
                if (gray.ok && !gray.text.empty()) {
                    return {true, false,
                            "{\"width\":48,\"height\":30,\"scale_factor\":1.0,\"bytes_b64\":\"\",\"content_hash\":\"" +
                                content_hash(gray.text) + "\"}"};
                }
            }
        }
        const Output image = host.grab(tool);
        if (!image.ok || image.text.compare(0, 2, "\xFF\xD8") != 0) continue;
        return {true, false,
                "{\"width\":" + std::to_string(width) + ",\"height\":" + std::to_string(height) +
                    ",\"scale_factor\":1.0,\"bytes_b64\":\"" + (pixels ? base64(image.text) : "") +
                    "\",\"content_hash\":\"" + content_hash(image.text) + "\"}"};
    }
    return failure("failed", "screen capture failed");
}

inline std::string joined(const std::vector<std::string>& keys) {
    std::string out;
    for (const auto& key : keys) out += (out.empty() ? "" : "+") + key;
    return out;
}

inline Reply synthesized(bool ok, const char* detail) {
    return outcome(ok, "hid_coordinate", ok ? detail : "xdotool failed to send input");
}

inline bool in_bounds(int x, int y, long width, long height) {
    return x >= 0 && y >= 0 && x < width && y < height;
}

inline Reply off_display() { return outcome(false, "hid_coordinate", "point is outside the display"); }

inline bool send(const Host& host, const std::vector<std::string>& modifiers, const std::vector<std::string>& steps,
                 const std::string& button) {
    const std::string held = joined(modifiers);
    std::vector<std::string> args{"xdotool"};
    if (!held.empty()) args.insert(args.end(), {"keydown", held});
    args.insert(args.end(), steps.begin(), steps.end());
    if (!held.empty()) args.insert(args.end(), {"keyup", held});
    if (host.run(args).ok) return true;
    host.run({"xdotool", "mouseup", button});
    if (!held.empty()) host.run({"xdotool", "keyup", held});
    return false;
}

inline Reply click(const Host& host, const Request& r, long width, long height) {
    if (!in_bounds(r.x, r.y, width, height)) return off_display();
    return synthesized(send(host, r.modifiers,
                            {"mousemove", std::to_string(r.x), std::to_string(r.y), "click", "--repeat",
                             std::to_string(r.clicks), "--delay", "60", r.button},
                            r.button),
                       "clicked");
}

inline bool move(const Host& host, const Request& r) {
    return host.run({"xdotool", "mousemove", std::to_string(r.x), std::to_string(r.y)}).ok;
}

inline Reply move_cursor(const Host& host, const Request& r, long width, long height) {
    return in_bounds(r.x, r.y, width, height) ? synthesized(move(host, r), "moved") : off_display();
}

inline Reply drag(const Host& host, const Request& r, long width, long height) {
    if (!in_bounds(r.x, r.y, width, height) || !in_bounds(r.to_x, r.to_y, width, height)) return off_display();
    std::vector<std::string> steps{"mousemove", std::to_string(r.x), std::to_string(r.y), "mousedown", r.button};
    constexpr int parts = 5;
    for (int n = 1; n <= parts; ++n)
        steps.insert(steps.end(), {"sleep", "0.03", "mousemove", std::to_string(r.x + (r.to_x - r.x) * n / parts),
                                   std::to_string(r.y + (r.to_y - r.y) * n / parts)});
    steps.insert(steps.end(), {"sleep", "0.03", "mouseup", r.button});
    return synthesized(send(host, r.modifiers, steps, r.button), "dragged");
}

inline Reply scroll(const Host& host, const Request& r, long width, long height) {
    if (r.has_point && !in_bounds(r.x, r.y, width, height)) return off_display();
    if (r.has_point && !move(host, r)) return synthesized(false, "");
    const auto axis = [&](int amount, const char* forward, const char* backward) {
        const std::string button = amount > 0 ? forward : backward;
        for (int left = (std::abs(amount) + kScrollNotch - 1) / kScrollNotch; left > 0; left -= kScrollBurst)
            if (!send(host, r.modifiers,
                      {"click", "--repeat", std::to_string(left < kScrollBurst ? left : kScrollBurst), "--delay", "1", button},
                      button))
                return false;
        return true;
    };
    return synthesized(axis(r.dy, "4", "5") && axis(r.dx, "6", "7"), "scrolled");
}

inline Reply type_text(const Host& host, const Request& r) {
    const bool brief = r.text.size() <= 1000;
    const std::size_t limit = brief ? 64 : 512;
    for (std::size_t start = 0; start < r.text.size();) {
        std::size_t end = start;
        for (std::size_t next = start; next < r.text.size() && next - start < limit; end = next)
            next += utf8_length(r.text, next);
        if (!host.run({"xdotool", "type", "--delay", brief ? "12" : "1", "--", r.text.substr(start, end - start)}).ok)
            return synthesized(false, "");
        start = end;
    }
    return synthesized(!r.submit || host.run({"xdotool", "key", "Return"}).ok, "typed");
}

inline Reply paste(const Host& host, const Request& r) {
    if (!host.has_tool("xclip")) return failure("unsupported", "paste needs xclip in PATH");
    if (!host.run_stdin({"xclip", "-selection", "clipboard"}, r.text))
        return outcome(false, "hid_coordinate", "xclip could not set the clipboard");
    return synthesized(host.run({"xdotool", "key", "ctrl+v"}).ok, "pasted");
}

inline Reply key_combo(const Host& host, const Request& r) {
    std::vector<std::string> keys = r.modifiers;
    keys.insert(keys.end(), r.keys.begin(), r.keys.end());
    return synthesized(host.run({"xdotool", "key", joined(keys)}).ok, "keys");
}

inline Reply input(const Host& host, const Request& r) {
    long width = 0, height = 0;
    if (!x11(host) || !display_size(host, width, height)) return no_x11(host);
    switch (r.op) {
    case Op::Click: return click(host, r, width, height);
    case Op::MoveCursor: return move_cursor(host, r, width, height);
    case Op::Drag: return drag(host, r, width, height);
    case Op::Scroll: return scroll(host, r, width, height);
    case Op::TypeText: return type_text(host, r);
    case Op::Paste: return paste(host, r);
    case Op::KeyCombo: return key_combo(host, r);
    default:
        return synthesized(host.run({"xdotool", r.down ? "keydown" : "keyup", joined(r.keys)}).ok,
                           r.down ? "key held" : "key released");
    }
}

inline std::string desktop_name(const std::string& name) {
    std::string out = lower(name);
    for (char& c : out)
        if (c == ' ') c = '-';
    return out;
}

inline bool safe_app_name(const std::string& name) {
    if (name.empty() || name.size() > 128 || name.front() == '-' || name.front() == '.' || name.front() == ' ' ||
        name.back() == ' ')
        return false;
    for (const char c : name) {
        const auto u = static_cast<unsigned char>(c);
        const bool word = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || u >= 0x80;
        if (!word && c != ' ' && c != '.' && c != '_' && c != '-' && c != '+') return false;
    }
    std::string stem = desktop_name(name);
    stem = stem.substr(0, stem.find('.'));
    while (!stem.empty() && (stem.back() == '-' || (stem.back() >= '0' && stem.back() <= '9'))) stem.pop_back();
    return !detail::one_of(stem, {"sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "busybox", "python", "perl",
                                  "ruby", "node", "env", "xargs", "sudo", "su", "doas", "pkexec", "rm", "dd", "mkfs",
                                  "shutdown", "reboot", "poweroff", "halt"});
}

inline Reply open_app(const Host& host, const std::string& name) {
    if (!safe_app_name(name)) return outcome(false, "post_to_pid", "blocked: not an application name");
    std::vector<std::string> candidates{name};
    if (desktop_name(name) != name) candidates.push_back(desktop_name(name));
    const bool desktop = host.has_tool("gtk-launch");
    bool ok = false;
    for (const auto& candidate : candidates)
        ok = ok || (desktop && host.launch({"gtk-launch", candidate}, kDesktopLaunchMs));
    for (const auto& candidate : candidates)
        ok = ok || (host.has_tool(candidate) && host.launch({candidate}, kBinaryLaunchMs));
    return outcome(ok, "post_to_pid", (ok ? "opened " : "application not found: ") + name);
}

inline Reply run(const Request& request, const Host& host) {
    switch (request.op) {
    case Op::Permissions: return permissions(host);
    case Op::Observe: return observe(host);
    case Op::CursorPos: return cursor_pos(host);
    case Op::ElementAt: return element_at(host, request);
    case Op::OpenUrl: return open_url(host, request.url);
    case Op::AudioCaps: return audio_caps(host);
    case Op::Click:
    case Op::MoveCursor:
    case Op::Drag:
    case Op::Scroll:
    case Op::TypeText:
    case Op::Paste:
    case Op::KeyCombo:
    case Op::KeyHold: return input(host, request);
    case Op::OpenApp: return open_app(host, request.app_name);
    case Op::Capture: return frame(host, true);
    case Op::FrameHash: return frame(host, false);
    case Op::StopStream: return {true, false, "{\"ok\":true}"};
    case Op::ResetInput: return outcome(true, "hid_coordinate", "input reset");
    case Op::Quit: break;
    }
    return {true, true, "{\"ok\":true}"};
}

inline Reply handle(const std::string& line, const Host& host) {
    Request request;
    Reply rejected;
    return parse_request(line, request, rejected) ? run(request, host) : rejected;
}

inline bool read_line(std::istream& in, std::string& line) {
    line.clear();
    char c = 0;
    bool any = false;
    while (in.get(c)) {
        if (c == '\n') return true;
        any = true;
        if (line.size() <= kMaxRequest) line += c;
    }
    return any;
}

inline void serve(std::istream& in, std::ostream& out, const Host& host) {
    std::string line;
    while (out && read_line(in, line)) {
        if (line.find_first_not_of(" \t\r") == std::string::npos) continue;
        const Reply reply = handle(line, host);
        out << reply.json << '\n' << std::flush;
        if (reply.quit) return;
    }
}

}
}
