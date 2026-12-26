#pragma once
#include <cmath>
#include <istream>
#include <ostream>

#include "core.h"

namespace sfl {
namespace os {

constexpr std::size_t kMaxRequest = 1u << 20;
constexpr double kMaxCoordinate = 1000000;

enum class Op { Permissions, Observe, CursorPos, ElementAt, OpenUrl, AudioCaps, Quit };

static const char* const kOps[] = {"permissions", "observe", "cursor_pos", "element_at", "open_url", "audio_caps", "quit"};

struct Request {
    Op op = Op::Permissions;
    int x = 0, y = 0;
    bool has_point = false;
    std::string url;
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
    const auto given = [&](const char* key) {
        const Json* found = args.get(key);
        return found && found->type != Json::Null;
    };
    if (out.op == Op::ElementAt && (given("x") || given("y"))) {
        out.has_point = coordinate(args, "x", out.x) && coordinate(args, "y", out.y);
        if (!out.has_point) {
            rejected = failure("invalid_request", "x and y must both be numbers, or both omitted");
            return false;
        }
    }
    if (out.op == Op::OpenUrl) {
        const Json* url = args.get("url");
        if (!url || url->type != Json::String) {
            rejected = outcome(false, "browser", "invalid arguments: missing string: url");
            return false;
        }
        out.url = url->text;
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

inline bool x11(const Host& host) { return detect_session(host.env) == Session::X11; }

inline bool x11_reachable(const Host& host) { return x11(host) && host.run({"xdotool", "getdisplaygeometry"}).ok; }

inline Reply no_x11() {
    return failure("unsupported", "desktop queries need an X11 session and xdotool; Wayland is not supported");
}

inline bool active_window(const Host& host, Window& out) {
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

inline std::string node_json(const Window& w) {
    return "{\"id\":" + quote("x11:" + w.id) + ",\"role\":\"window\",\"title\":" + quote(w.title) +
           ",\"bounds\":" + bounds_json(w) +
           ",\"enabled\":true,\"focused\":true,\"secure\":false,\"actions\":[],\"depth\":0}";
}

inline std::string content_hash(const std::string& data) {
    std::uint64_t hash = 14695981039346656037ull;
    for (const char c : data) hash = (hash ^ static_cast<unsigned char>(c)) * 1099511628211ull;
    std::string out(16, '0');
    for (int i = 15; i >= 0; --i, hash >>= 4) out[static_cast<std::size_t>(i)] = "0123456789abcdef"[hash & 15];
    return out;
}

inline Reply observe(const Host& host) {
    if (!x11_reachable(host)) return no_x11();
    Window window;
    if (!active_window(host, window)) return failure("target_not_found", "no active window");
    long width = 0, height = 0;
    const Output screen = host.run({"xdotool", "getdisplaygeometry"});
    const std::size_t gap = screen.text.find(' ');
    if (!screen.ok || gap == std::string::npos || !integer(screen.text, width) ||
        !integer(screen.text.substr(gap + 1), height) || width <= 0 || height <= 0)
        return failure("failed", "display geometry unavailable");
    const std::string w = std::to_string(width), h = std::to_string(height);
    const std::string nodes = "[" + node_json(window) + "]";
    const std::string seed = window.app + '\n' + window.title + '\n' + nodes;
    return {true, false,
            "{\"seq\":0,\"timestamp_ms\":" + std::to_string(host.now_ms()) + ",\"app_name\":" + quote(window.app) +
                ",\"app_pid\":" + std::to_string(window.pid) + ",\"window_title\":" + quote(window.title) +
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
    if (!x11(host) || !pointer(host, x, y)) return no_x11();
    return {true, false, "{\"x\":" + std::to_string(x) + ",\"y\":" + std::to_string(y) + "}"};
}

inline Reply element_at(const Host& host, const Request& request) {
    if (!x11_reachable(host)) return no_x11();
    long x = request.x, y = request.y;
    if (!request.has_point && !pointer(host, x, y)) return failure("failed", "cursor position unavailable");
    Window window;
    if (!active_window(host, window) || x < window.x || y < window.y || x - window.x >= window.w ||
        y - window.y >= window.h)
        return failure("target_not_found", "no active window at that point");
    return {true, false,
            "{\"app_name\":" + quote(window.app) + ",\"window_title\":" + quote(window.title) +
                ",\"role\":\"window\",\"title\":" + quote(window.title) +
                ",\"value\":\"\",\"bounds\":" + bounds_json(window) + ",\"secure\":false}"};
}

inline Reply permissions(const Host& host) {
    const bool reachable = x11_reachable(host);
    const char* note = reachable ? "X11 window-level access via xdotool; screen capture is not implemented"
                                 : "Desktop queries need an X11 session and xdotool; Wayland is not supported";
    return {true, false,
            std::string("{\"accessibility\":") + boolean(reachable) +
                ",\"screen_recording\":false,\"input_monitoring\":" + boolean(reachable) + ",\"note\":" + quote(note) +
                "}"};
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

inline Reply run(const Request& request, const Host& host) {
    switch (request.op) {
    case Op::Permissions: return permissions(host);
    case Op::Observe: return observe(host);
    case Op::CursorPos: return cursor_pos(host);
    case Op::ElementAt: return element_at(host, request);
    case Op::OpenUrl: return open_url(host, request.url);
    case Op::AudioCaps: return audio_caps(host);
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
