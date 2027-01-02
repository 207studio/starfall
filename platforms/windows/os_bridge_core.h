#pragma once
#include "overlay_core.h"
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <deque>
#include <optional>
#include <string>
#include <vector>

namespace sfb {

enum class Op {
    Permissions, Observe, Capture, Click, MoveCursor, Drag, Scroll, TypeText, Paste, KeyCombo,
    OpenApp, OpenUrl, AxAction, AxSetValue, AudioCaps, CursorPos, ElementAt, Quit, FrameHash, KeyHold, ResetInput,
    WaitFrameChange, SetCursorSpeed, AudioStart, AudioStop, AudioPoll, FocusApp, StopStream
};

static const char* const kOps[] = {"permissions", "observe", "capture", "click", "move_cursor", "drag", "scroll", "type_text",
                                   "paste", "key_combo", "open_app", "open_url", "ax_action", "ax_set_value", "audio_caps",
                                   "cursor_pos", "element_at", "quit", "frame_hash", "key_hold", "reset_input",
                                   "wait_frame_change", "set_cursor_speed", "audio_start", "audio_stop", "audio_poll", "focus_app",
                                   "stop_stream"};

enum class Button { Left, Right, Middle };

struct Point {
    std::int32_t x = 0, y = 0;
};

struct CursorSpeed {
    std::uint32_t duration_ms = 0, steps = 0;
};

inline std::optional<CursorSpeed> parse_cursor_speed(const std::string& speed) {
    if (speed == "slow") return CursorSpeed{320, 28};
    if (speed == "normal") return CursorSpeed{160, 16};
    if (speed == "fast") return CursorSpeed{70, 8};
    if (speed == "instant") return CursorSpeed{};
    return std::nullopt;
}

inline std::vector<Point> glide_points(Point from, Point to, std::uint32_t steps) {
    std::vector<Point> points;
    points.reserve(steps);
    for (std::uint32_t i = 0; i < steps; ++i) {
        const double left = 1.0 - (i + 1.0) / steps;
        const auto at = [left](double a, double b) {
            return static_cast<std::int32_t>(std::lround(a + (b - a) * (1.0 - left * left * left)));
        };
        points.push_back({at(from.x, to.x), at(from.y, to.y)});
    }
    return points;
}

struct Request {
    Op op = Op::Permissions;
    Point point, from, to;
    bool has_point = false;
    Button button = Button::Left;
    std::uint32_t clicks = 1;
    std::int32_t dx = 0, dy = 0;
    bool submit = false, down = false;
    std::string text, app_name, url, node_id, action, value, key;
    std::vector<std::string> keys, modifiers;
    std::optional<CursorSpeed> speed;
    std::optional<std::string> since_hash;
    std::uint32_t timeout_ms = 400;
    std::uint32_t app_pid = 0;
    std::uint64_t window_id = 0;
};

constexpr std::size_t kMaxRequest = 1u << 20;

constexpr double kMaxNumber = 1000000;
constexpr std::int32_t kMaxScroll = 100000;

inline bool integer_field(const sfo::Json& j, const char* key, std::int32_t& out) {
    const sfo::Json* found = j.get(key);
    if (!found || found->type != sfo::Json::Number || !(std::fabs(found->number) <= kMaxNumber)) return false;
    out = static_cast<std::int32_t>(std::lround(found->number));
    return true;
}

inline bool point_fields(const sfo::Json& j, const char* x, const char* y, Point& out) {
    return integer_field(j, x, out.x) && integer_field(j, y, out.y);
}

inline bool present(const sfo::Json& j, const char* key) {
    const sfo::Json* found = j.get(key);
    return found && found->type != sfo::Json::Null;
}

inline bool optional_point(const sfo::Json& args, Point& out, bool& has, std::string& error) {
    const sfo::Json* nested = args.get("point");
    has = false;
    if (nested && nested->type != sfo::Json::Null) {
        has = nested->type == sfo::Json::Object && point_fields(*nested, "x", "y", out);
    } else if (present(args, "x") || present(args, "y")) {
        has = point_fields(args, "x", "y", out);
    } else {
        return true;
    }
    if (!has) error = "point requires numeric x and y";
    return has;
}

inline bool is_modifier(const std::string& name);

inline bool build_request(const std::string& op, const sfo::Json& args, Request& out, std::string& error) {
    out = Request();
    std::size_t index = 0;
    const std::size_t count = sizeof(kOps) / sizeof(kOps[0]);
    while (index < count && op != kOps[index]) ++index;
    if (index == count) {
        error = "unknown op";
        return false;
    }
    out.op = static_cast<Op>(index);
    if (args.type != sfo::Json::Object) {
        error = "args must be an object";
        return false;
    }
    const auto text = [&](const char* key, std::string& into) {
        if (sfo::read::text(args.get(key), into)) return true;
        error = std::string("missing string: ") + key;
        return false;
    };
    const auto button = [&] {
        static const char* const buttons[] = {"left", "right", "middle"};
        if (!present(args, "button") || sfo::read::name(args.get("button"), buttons, out.button)) return true;
        error = "button must be left, right or middle";
        return false;
    };
    const auto modifiers = [&] {
        if (!present(args, "modifiers")) return true;
        const sfo::Json& list = *args.get("modifiers");
        bool ok = list.type == sfo::Json::Array && list.items.size() <= 8;
        for (const auto& item : list.items) {
            ok = ok && item.type == sfo::Json::String && is_modifier(item.text);
            if (ok) out.modifiers.push_back(item.text);
        }
        if (!ok) error = "modifiers must be a list of modifier key names";
        return ok;
    };
    if (out.op == Op::SetCursorSpeed ||
        ((out.op == Op::Click || out.op == Op::MoveCursor || out.op == Op::Drag) && args.get("speed"))) {
        std::string speed;
        if (text("speed", speed)) out.speed = parse_cursor_speed(speed);
        if (!out.speed) {
            error = "speed must be slow, normal, fast or instant";
            return false;
        }
    }
    switch (out.op) {
    case Op::WaitFrameChange:
        if (args.get("since_hash") && !text("since_hash", out.since_hash.emplace())) return false;
        if (const auto* timeout = args.get("timeout_ms")) {
            if (timeout->type != sfo::Json::Number) {
                error = "timeout_ms must be a number";
                return false;
            }
            out.timeout_ms = static_cast<std::uint32_t>(std::clamp(timeout->number, 0.0, 10000.0));
        }
        return true;
    case Op::AudioStart: {
        std::string source;
        if (text("source", source) && source == "mic") return true;
        error = "source must be mic";
        return false;
    }
    case Op::AudioStop:
    case Op::AudioPoll:
    case Op::SetCursorSpeed:
    case Op::Permissions:
    case Op::Observe:
    case Op::Capture:
    case Op::AudioCaps:
    case Op::CursorPos:
    case Op::Quit:
    case Op::FrameHash:
    case Op::ResetInput:
    case Op::StopStream:
        return true;
    case Op::KeyHold: {
        const sfo::Json* down = args.get("down");
        if (!text("key", out.key)) return false;
        if (!down || down->type != sfo::Json::Bool) {
            error = "down must be a boolean";
            return false;
        }
        out.down = down->boolean;
        return true;
    }
    case Op::ElementAt:
        return optional_point(args, out.point, out.has_point, error);
    case Op::Click: {
        if (!optional_point(args, out.point, out.has_point, error)) return false;
        if (!out.has_point) {
            error = "click requires x and y";
            return false;
        }
        if (!button() || !modifiers()) return false;
        double clicks = 1;
        if (present(args, "clicks") && !sfo::read::integer(args.get("clicks"), 1, 3, clicks)) {
            error = "clicks must be 1 to 3";
            return false;
        }
        out.clicks = static_cast<std::uint32_t>(clicks);
        return true;
    }
    case Op::MoveCursor:
        if (!optional_point(args, out.point, out.has_point, error)) return false;
        if (!out.has_point) error = "move_cursor requires x and y";
        return out.has_point;
    case Op::Drag:
        if (point_fields(args, "from_x", "from_y", out.from) && point_fields(args, "to_x", "to_y", out.to)) return button() && modifiers();
        error = "drag requires from_x, from_y, to_x, to_y";
        return false;
    case Op::Scroll:
        if ((present(args, "dx") && !integer_field(args, "dx", out.dx)) || (present(args, "dy") && !integer_field(args, "dy", out.dy)) ||
            out.dx < -kMaxScroll || out.dx > kMaxScroll || out.dy < -kMaxScroll || out.dy > kMaxScroll) {
            error = "dx and dy must be numbers within 100000";
            return false;
        }
        return modifiers() && optional_point(args, out.point, out.has_point, error);
    case Op::TypeText:
        if (present(args, "submit")) {
            const sfo::Json* submit = args.get("submit");
            if (submit->type != sfo::Json::Bool) {
                error = "submit must be a boolean";
                return false;
            }
            out.submit = submit->boolean;
        }
        return text("text", out.text);
    case Op::Paste:
        return text("text", out.text);
    case Op::KeyCombo: {
        const sfo::Json* keys = args.get("keys");
        if (keys && keys->type == sfo::Json::Array && !keys->items.empty() && keys->items.size() <= 16) {
            for (const auto& key : keys->items) {
                if (key.type != sfo::Json::String) break;
                out.keys.push_back(key.text);
            }
            if (out.keys.size() == keys->items.size()) return true;
        }
        error = "keys must be a non-empty list of known key names";
        return false;
    }
    case Op::OpenApp:
        return text("app_name", out.app_name);
    case Op::FocusApp: {
        double pid = 0;
        if (present(args, "app_pid") && sfo::read::integer(args.get("app_pid"), 0, 4294967295.0, pid))
            out.app_pid = static_cast<std::uint32_t>(pid);
        double wid = 0;
        if (present(args, "window_id") && sfo::read::integer(args.get("window_id"), 0, 9007199254740991.0, wid))
            out.window_id = static_cast<std::uint64_t>(wid);
        if (present(args, "app_name")) sfo::read::text(args.get("app_name"), out.app_name);
        if (out.app_pid == 0 && out.window_id == 0 && out.app_name.empty()) {
            error = "app_pid, window_id or app_name required";
            return false;
        }
        return true;
    }
    case Op::OpenUrl:
        return text("url", out.url);
    case Op::AxAction:
        return text("node_id", out.node_id) && text("action", out.action);
    case Op::AxSetValue:
        return text("node_id", out.node_id) && text("value", out.value);
    }
    return false;
}

inline bool parse_request(const std::string& source, Request& out, std::string& error, std::string* seen = nullptr) {
    sfo::Json root;
    if (source.size() > kMaxRequest || !sfo::JsonParser::parse(source, root) || root.type != sfo::Json::Object) {
        error = "request is not a JSON object";
        return false;
    }
    std::string op;
    if (!sfo::read::text(root.get("op"), op)) {
        error = "missing string: op";
        return false;
    }
    if (seen) *seen = op;
    sfo::Json args;
    args.type = sfo::Json::Object;
    if (present(root, "args")) args = *root.get("args");
    return build_request(op, args, out, error);
}

inline std::string lower(std::string s) {
    for (char& c : s)
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
    return s;
}

inline bool safe_url(const std::string& url) {
    if (url.empty() || url.size() > 8192) return false;
    for (const char c : url)
        if (static_cast<unsigned char>(c) <= 0x20 || c == 0x7F || c == '"' || c == '\\' || c == '<' || c == '>') return false;
    const std::string head = lower(url.substr(0, 8));
    std::size_t host = 0;
    if (head.compare(0, 7, "http://") == 0) host = 7;
    else if (head == "https://") host = 8;
    else return false;
    return host < url.size() && std::string("/?#:@").find(url[host]) == std::string::npos;
}

inline bool safe_app_name(const std::string& name) {
    if (name.empty() || name.size() > 128 || name.front() == '-' || name.front() == '.' || name.front() == ' ' ||
        name.back() == ' ' || name.back() == '.')
        return false;
    for (const char c : name)
        if (static_cast<unsigned char>(c) < 0x20 || std::string("/\\:*?\"<>|%").find(c) != std::string::npos) return false;
    const std::string held = lower(name);
    for (const char* extension : {".bat", ".cmd", ".com", ".cpl", ".hta", ".js", ".jse", ".lnk", ".msc", ".msi", ".ps1", ".reg",
                                  ".scr", ".url", ".vbe", ".vbs", ".wsf", ".wsh", ".pif", ".jar", ".appref-ms"}) {
        const std::size_t n = std::strlen(extension);
        if (held.size() >= n && held.compare(held.size() - n, n, extension) == 0) return false;
    }
    const std::size_t dot = held.size() > 4 && held.compare(held.size() - 4, 4, ".exe") == 0 ? held.size() - 4 : held.size();
    for (const char* blocked : {"cmd", "powershell", "pwsh", "wscript", "cscript", "mshta", "reg", "regedit", "diskpart", "format",
                                "shutdown", "rundll32", "msiexec", "bcdedit", "certutil", "bitsadmin"})
        if (held.compare(0, dot, blocked) == 0) return false;
    return true;
}

struct Key {
    std::uint16_t vk = 0;
    bool extended = false;
    bool modifier = false;
};

inline bool map_key(const std::string& source, Key& out) {
    struct Named {
        const char* name;
        std::uint16_t vk;
        bool extended;
        bool modifier;
    };
    static const Named named[] = {
        {"ctrl", 0x11, false, true}, {"control", 0x11, false, true}, {"cmd", 0x11, false, true}, {"command", 0x11, false, true},
        {"meta", 0x11, false, true}, {"alt", 0x12, false, true}, {"option", 0x12, false, true}, {"shift", 0x10, false, true},
        {"win", 0x5B, true, true}, {"super", 0x5B, true, true},
        {"enter", 0x0D, false, false}, {"return", 0x0D, false, false}, {"tab", 0x09, false, false},
        {"escape", 0x1B, false, false}, {"esc", 0x1B, false, false}, {"backspace", 0x08, false, false},
        {"delete", 0x2E, true, false}, {"del", 0x2E, true, false}, {"insert", 0x2D, true, false}, {"space", 0x20, false, false},
        {"left", 0x25, true, false}, {"up", 0x26, true, false}, {"right", 0x27, true, false}, {"down", 0x28, true, false},
        {"home", 0x24, true, false}, {"end", 0x23, true, false}, {"pageup", 0x21, true, false}, {"pagedown", 0x22, true, false},
        {";", 0xBA, false, false}, {"=", 0xBB, false, false}, {",", 0xBC, false, false}, {"-", 0xBD, false, false},
        {".", 0xBE, false, false}, {"/", 0xBF, false, false}, {"`", 0xC0, false, false}, {"[", 0xDB, false, false},
        {"\\", 0xDC, false, false}, {"]", 0xDD, false, false}, {"'", 0xDE, false, false},
        {"mute", 0xAD, true, false}, {"volume_down", 0xAE, true, false}, {"volume_up", 0xAF, true, false},
        {"media_next", 0xB0, true, false}, {"media_previous", 0xB1, true, false}, {"play_pause", 0xB3, true, false}};
    const std::string key = lower(source);
    out = Key();
    for (const auto& n : named)
        if (key == n.name) {
            out = {n.vk, n.extended, n.modifier};
            return true;
        }
    if (key.size() == 1 && ((key[0] >= 'a' && key[0] <= 'z') || (key[0] >= '0' && key[0] <= '9'))) {
        out.vk = static_cast<std::uint16_t>(key[0] >= 'a' ? key[0] - 'a' + 'A' : key[0]);
        return true;
    }
    if (key.size() >= 2 && key.size() <= 3 && key[0] == 'f' && key[1] != '0' &&
        key.find_first_not_of("0123456789", 1) == std::string::npos) {
        const int n = std::atoi(key.c_str() + 1);
        if (n <= 24) {
            out.vk = static_cast<std::uint16_t>(0x70 + n - 1);
            return true;
        }
    }
    return false;
}

inline bool is_modifier(const std::string& name) {
    Key key;
    return map_key(name, key) && key.modifier;
}

struct Stroke {
    std::vector<Key> modifiers, keys;
};

inline bool media(const Key& key) { return key.vk >= 0xAD && key.vk <= 0xB3; }

inline bool map_combo(const std::vector<std::string>& names, Stroke& out) {
    static const std::pair<const char*, std::vector<const char*>> shortcuts[] = {
        {"browser_back", {"alt", "left"}}, {"browser_forward", {"alt", "right"}}, {"browser_refresh", {"ctrl", "r"}},
        {"new_tab", {"ctrl", "t"}}, {"close_tab", {"ctrl", "w"}}, {"reopen_tab", {"ctrl", "shift", "t"}},
        {"address_bar", {"ctrl", "l"}}};
    out = Stroke();
    const auto add = [&](const std::string& name) {
        Key key;
        if (!map_key(name, key)) return false;
        (key.modifier ? out.modifiers : out.keys).push_back(key);
        return true;
    };
    for (const auto& name : names) {
        if (add(name)) continue;
        const std::string wanted = lower(name);
        bool expanded = false;
        for (const auto& shortcut : shortcuts)
            if (wanted == shortcut.first) {
                for (const char* part : shortcut.second) add(part);
                expanded = true;
            }
        if (!expanded) return false;
    }
    for (const auto& key : out.keys)
        if (media(key) && names.size() != 1) return false;
    return !names.empty();
}

struct Control {
    const char* role;
    bool editable;
    bool secure;
};

inline Control classify(const std::string& class_name, std::uint32_t style) {
    const std::string c = lower(class_name);
    const auto has = [&](const char* part) { return c.find(part) != std::string::npos; };
    if (has("edit")) return {(style & 0x0004u) ? "text_area" : "text_field", true, (style & 0x0020u) != 0 && !has("richedit")};
    if (has("combobox")) return {"combo_box", false, false};
    if (has("button")) {
        const std::uint32_t kind = style & 0x000Fu;
        if (kind == 2 || kind == 3 || kind == 5 || kind == 6) return {"check_box", false, false};
        if (kind == 4 || kind == 9) return {"radio_button", false, false};
        if (kind == 7) return {"group", false, false};
        return {"button", false, false};
    }
    if (has("static")) return {"static_text", false, false};
    if (has("listbox") || has("listview") || has("treeview")) return {"list", false, false};
    if (has("tabcontrol")) return {"group", false, false};
    if (has("toolbar")) return {"toolbar", false, false};
    if (has("scrollbar")) return {"scroll_area", false, false};
    if (has("syslink")) return {"link", false, false};
    if (c == "#32770") return {"dialog", false, false};
    return {"unknown", false, false};
}

inline const char* uia_role(int control_type) {
    switch (control_type) {
    case 50000: case 50031: case 50035: return "button";
    case 50002: return "check_box";
    case 50003: return "combo_box";
    case 50004: case 50016: return "text_field";
    case 50005: return "link";
    case 50006: return "image";
    case 50007: case 50024: case 50029: return "list_item";
    case 50008: case 50023: case 50028: case 50036: return "list";
    case 50011: return "menu_item";
    case 50013: return "radio_button";
    case 50014: return "scroll_area";
    case 50019: return "tab";
    case 50020: case 50022: return "static_text";
    case 50021: case 50040: return "toolbar";
    case 50032: return "window";
    case 50001: case 50009: case 50010: case 50017: case 50018: case 50026: case 50030: case 50033: case 50034: case 50037:
    case 50039: return "group";
    default: return "unknown";
    }
}

inline bool interactive(const std::string& role) {
    for (const char* name : {"button", "text_field", "text_area", "link", "menu_item", "tab", "check_box", "radio_button", "combo_box",
                             "list_item"})
        if (role == name) return true;
    return false;
}

struct NodeRef {
    std::uint64_t window = 0;
    std::string runtime;
};

inline bool parse_node_id(const std::string& id, NodeRef& out) {
    out = NodeRef();
    const bool uia = id.compare(0, 4, "uia:") == 0;
    if (!uia && id.compare(0, 5, "hwnd:") != 0) return false;
    std::size_t at = uia ? 4 : 5;
    const std::size_t first = at;
    for (; at < id.size() && at - first < 20 && id[at] >= '0' && id[at] <= '9'; ++at)
        out.window = out.window * 10 + static_cast<std::uint64_t>(id[at] - '0');
    if (at == first || out.window == 0) return false;
    if (!uia) return at == id.size();
    if (at + 1 >= id.size() || id[at] != ':') return false;
    out.runtime = id.substr(at + 1);
    return out.runtime.find_first_not_of("-.0123456789") == std::string::npos;
}

struct Bounds {
    std::int32_t x = 0, y = 0;
    std::uint32_t w = 0, h = 0;
};

struct Node {
    std::string id, role, title, value, parent_id;
    bool has_value = false, enabled = true, focused = false, secure = false;
    Bounds bounds;
    std::uint32_t depth = 0;
};

struct Display {
    std::uint32_t width = 0, height = 0;
};

struct Snapshot {
    std::int64_t timestamp_ms = 0;
    std::string app_name, window_title;
    std::uint32_t app_pid = 0;
    std::uint64_t window_id = 0;
    Bounds window;
    Display display;
    std::vector<Node> nodes;
};

inline const char* boolean(bool value) { return value ? "true" : "false"; }

inline std::uint64_t fnv1a(const void* data, std::size_t size, std::uint64_t hash = 14695981039346656037ull) {
    const auto* bytes = static_cast<const unsigned char*>(data);
    for (std::size_t i = 0; i < size; ++i) hash = (hash ^ bytes[i]) * 1099511628211ull;
    return hash;
}

inline std::string hex64(std::uint64_t value) {
    std::string out(16, '0');
    for (int i = 15; i >= 0; --i, value >>= 4) out[static_cast<std::size_t>(i)] = "0123456789abcdef"[value & 15];
    return out;
}

inline std::string bounds_json(const Bounds& b) {
    return "{\"x\":" + std::to_string(b.x) + ",\"y\":" + std::to_string(b.y) + ",\"w\":" + std::to_string(b.w) +
           ",\"h\":" + std::to_string(b.h) + "}";
}

inline std::string node_json(const Node& n) {
    std::string out = "{\"id\":" + sfo::quote_json(n.id) + ",\"role\":" + sfo::quote_json(n.role) +
                      ",\"title\":" + sfo::quote_json(n.title);
    if (n.has_value && !n.secure) out += ",\"value\":" + sfo::quote_json(n.value);
    out += ",\"bounds\":" + bounds_json(n.bounds) + ",\"enabled\":" + boolean(n.enabled) + ",\"focused\":" + boolean(n.focused) +
           ",\"secure\":" + boolean(n.secure) + ",\"actions\":[],\"depth\":" + std::to_string(n.depth);
    if (!n.parent_id.empty()) out += ",\"parent_id\":" + sfo::quote_json(n.parent_id);
    return out + "}";
}

inline std::string snapshot_json(const Snapshot& s) {
    std::string nodes = "[";
    for (std::size_t i = 0; i < s.nodes.size(); ++i) {
        if (i) nodes += ',';
        nodes += node_json(s.nodes[i]);
    }
    nodes += ']';
    const std::string seed = s.app_name + '\n' + s.window_title + '\n' + bounds_json(s.window) + nodes;
    const std::string w = std::to_string(s.display.width), h = std::to_string(s.display.height);
    return "{\"seq\":0,\"timestamp_ms\":" + std::to_string(s.timestamp_ms) + ",\"app_name\":" + sfo::quote_json(s.app_name) +
           ",\"app_pid\":" + std::to_string(s.app_pid) + ",\"window_id\":" + std::to_string(s.window_id) +
           ",\"window_title\":" + sfo::quote_json(s.window_title) +
           ",\"window_bounds\":" + bounds_json(s.window) + ",\"display\":{\"id\":0,\"width_px\":" + w + ",\"height_px\":" + h +
           ",\"width_pt\":" + w + ".0,\"height_pt\":" + h + ".0,\"scale_factor\":1.0,\"origin_x\":0,\"origin_y\":0},\"nodes\":" +
           nodes + ",\"content_hash\":\"" + hex64(fnv1a(seed.data(), seed.size())) + "\"}";
}

struct Element {
    std::string app_name, window_title, role, title, value;
    std::uint64_t window_id = 0;
    Bounds bounds;
    bool secure = false;
};

inline std::string ok_json() { return "{\"ok\":true}"; }

inline std::string quit_json() { return ok_json(); }

inline std::string cursor_json(Point p) { return "{\"x\":" + std::to_string(p.x) + ",\"y\":" + std::to_string(p.y) + "}"; }

inline std::string element_json(const Element& e) {
    const std::string hidden;
    return "{\"app_name\":" + sfo::quote_json(e.app_name) + ",\"window_id\":" + std::to_string(e.window_id) +
           ",\"window_title\":" + sfo::quote_json(e.window_title) +
           ",\"role\":" + sfo::quote_json(e.role) + ",\"title\":" + sfo::quote_json(e.secure ? hidden : e.title) +
           ",\"value\":" + sfo::quote_json(e.secure ? hidden : e.value) + ",\"bounds\":" + bounds_json(e.bounds) +
           ",\"secure\":" + boolean(e.secure) + "}";
}

inline std::string permissions_json(bool desktop, bool elevated) {
    const char* note = !desktop   ? "No interactive input desktop (locked, service session or secure desktop)"
                       : elevated ? ""
                                  : "Elevated windows reject input from a non-elevated process";
    return std::string("{\"accessibility\":") + boolean(desktop) + ",\"screen_recording\":" + boolean(desktop) +
           ",\"input_monitoring\":" + boolean(desktop) + ",\"note\":" + sfo::quote_json(note) + "}";
}

inline std::string audio_json(bool mic, bool loopback, bool ready = false) {
    return std::string("{\"mic_available\":") + boolean(mic) + ",\"loopback_available\":" + boolean(loopback) +
           ",\"local_stt_ready\":" + boolean(ready) + ",\"note\":\"WASAPI default endpoints; " +
           (ready ? "local speech-to-text configured" : "local speech-to-text is not bundled") + "\"}";
}

inline std::string base64(const unsigned char* data, std::size_t size) {
    static const char* const table = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    out.reserve((size + 2) / 3 * 4);
    for (std::size_t i = 0; i < size; i += 3) {
        const std::size_t left = size - i;
        const std::uint32_t chunk = (static_cast<std::uint32_t>(data[i]) << 16) |
                                    (left > 1 ? static_cast<std::uint32_t>(data[i + 1]) << 8 : 0u) |
                                    (left > 2 ? static_cast<std::uint32_t>(data[i + 2]) : 0u);
        out += table[(chunk >> 18) & 63];
        out += table[(chunk >> 12) & 63];
        out += left > 1 ? table[(chunk >> 6) & 63] : '=';
        out += left > 2 ? table[chunk & 63] : '=';
    }
    return out;
}

inline std::string frame_json(std::uint32_t width, std::uint32_t height, double scale, const std::string& bytes,
                              const std::string& hash) {
    return "{\"width\":" + std::to_string(width) + ",\"height\":" + std::to_string(height) +
           ",\"scale_factor\":" + std::to_string(scale) + ",\"bytes_b64\":\"" + bytes + "\",\"content_hash\":\"" + hash + "\"}";
}

inline std::string frame_json(std::uint32_t width, std::uint32_t height, double scale, const std::vector<unsigned char>& jpeg) {
    return frame_json(width, height, scale, base64(jpeg.data(), jpeg.size()), hex64(fnv1a(jpeg.data(), jpeg.size())));
}

constexpr int kHashWidth = 48, kHashHeight = 30;

inline std::string change_json(bool changed, const std::string& hash, std::uint64_t elapsed, std::uint64_t seq) {
    return std::string("{\"changed\":") + boolean(changed) + ",\"content_hash\":" + sfo::quote_json(hash) +
           ",\"elapsed_ms\":" + std::to_string(elapsed) + ",\"seq\":" + std::to_string(seq) + "}";
}

struct Transcript {
    std::int64_t start, end;
    std::string text;
};

inline std::string audio_poll_json(std::uint8_t level, bool running, const std::deque<Transcript>& segments) {
    std::string out = "{\"audio_level\":" + std::to_string(level) + ",\"running\":" + boolean(running) + ",\"segments\":[";
    for (const auto& segment : segments) {
        if (out.back() != '[') out += ',';
        out += "{\"source\":\"mic\",\"started_at_ms\":" + std::to_string(segment.start) +
               ",\"ended_at_ms\":" + std::to_string(segment.end) + ",\"text\":" + sfo::quote_json(segment.text) + "}";
    }
    return out + "]}";
}

inline double pcm_rms(const std::int16_t* samples, std::size_t count) {
    if (!samples || !count) return 0;
    double energy = 0;
    for (std::size_t i = 0; i < count; ++i) energy += double(samples[i]) * samples[i];
    return std::sqrt(energy / static_cast<double>(count)) / 32768.0;
}

inline std::uint8_t audio_level(double rms) {
    if (!(rms > 0)) return 0;
    return static_cast<std::uint8_t>(std::clamp((60 + 20 * std::log10(rms)) * 100 / 60, 0.0, 100.0));
}

constexpr std::uint32_t kMicRate = 16000;

struct VoiceActivity {
    std::uint32_t length = 0, quiet = 0;

    bool append(std::uint8_t level, std::uint32_t frames) {
        if (level < 30 && !length) return false;
        length += frames;
        quiet = level < 30 ? quiet + frames : 0;
        return length >= kMicRate * 12 || quiet >= kMicRate / 2;
    }
};

inline std::string gray_hash(const unsigned char* bgra, std::size_t pixels) {
    std::vector<unsigned char> gray(pixels);
    for (std::size_t i = 0; i < pixels; ++i, bgra += 4)
        gray[i] = static_cast<unsigned char>((bgra[0] * 29 + bgra[1] * 150 + bgra[2] * 77) >> 8);
    return hex64(fnv1a(gray.data(), gray.size()));
}

inline std::string desktop_hash(const std::uint8_t* bgra, int width, int height, std::size_t pitch) {
    if (!bgra || width <= 0 || height <= 0 || pitch < static_cast<std::size_t>(width) * 4) return {};
    std::uint8_t sample[kHashWidth * kHashHeight * 4];
    for (int y = 0; y < kHashHeight; ++y) {
        const auto row = static_cast<std::size_t>((2 * y + 1) * height / (2 * kHashHeight)) * pitch;
        for (int x = 0; x < kHashWidth; ++x) {
            const auto col = static_cast<std::size_t>((2 * x + 1) * width / (2 * kHashWidth)) * 4;
            std::memcpy(sample + (y * kHashWidth + x) * 4, bgra + row + col, 4);
        }
    }
    return gray_hash(sample, kHashWidth * kHashHeight);
}

inline std::string desktop_hash(const std::uint8_t* bgra, int width, int height) {
    if (width <= 0 || height <= 0) return {};
    return desktop_hash(bgra, width, height, static_cast<std::size_t>(width) * 4);
}

inline std::string outcome_json(bool ok, const char* rung, const std::string& detail) {
    return std::string("{\"ok\":") + boolean(ok) + ",\"rung\":\"" + rung + "\",\"detail\":" + sfo::quote_json(detail) + "}";
}

inline std::string failure_json(const char* error, const std::string& detail) {
    return std::string("{\"ok\":false,\"error\":\"") + error + "\",\"detail\":" + sfo::quote_json(detail) + "}";
}

inline const char* rung_of(Op op) {
    switch (op) {
    case Op::OpenApp: return "post_to_pid";
    case Op::OpenUrl: return "browser";
    case Op::AudioStart:
    case Op::AudioStop:
    case Op::AxAction: return "ax_action";
    case Op::AxSetValue: return "ax_attribute";
    default: return "hid_coordinate";
    }
}

inline bool known_op(const std::string& op) {
    for (const char* name : kOps)
        if (op == name) return true;
    return false;
}

inline std::string rejection_json(const std::string& op, const std::string& error) {
    if (op.empty()) return failure_json("invalid_request", error);
    if (!known_op(op)) return failure_json("unknown_op", "unknown op: " + op);
    std::size_t index = 0;
    while (op != kOps[index]) ++index;
    if (static_cast<Op>(index) == Op::ElementAt) return failure_json("invalid_request", error);
    return outcome_json(false, rung_of(static_cast<Op>(index)), "invalid arguments: " + error);
}

}
