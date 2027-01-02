#pragma once
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <functional>
#include <string>
#include <utility>
#include <vector>

namespace sfl {

constexpr const char* kDefaultUrl = "http://127.0.0.1:4317/";
constexpr std::size_t kMaxLine = 64 * 1024;

using Env = std::function<std::string(const char*)>;

inline Env process_env() {
    return [](const char* name) {
        const char* value = std::getenv(name);
        return std::string(value ? value : "");
    };
}

struct Json {
    enum Type { Null, Bool, Number, String, Array, Object };
    Type type = Null;
    bool flag = false;
    std::string text;
    std::vector<Json> items;
    std::vector<std::pair<std::string, Json>> fields;

    const Json* get(const std::string& key) const {
        for (const auto& field : fields)
            if (field.first == key) return &field.second;
        return nullptr;
    }
};

class JsonReader {
public:
    explicit JsonReader(const std::string& source) : s(source) {}

    bool document(Json& out) {
        if (!value(out, 0)) return false;
        space();
        return i == s.size();
    }

private:
    const std::string& s;
    std::size_t i = 0;

    void space() {
        while (i < s.size() && (s[i] == ' ' || s[i] == '\t' || s[i] == '\r' || s[i] == '\n')) ++i;
    }

    bool eat(char c) {
        space();
        if (i >= s.size() || s[i] != c) return false;
        ++i;
        return true;
    }

    bool word(const char* literal) {
        const std::string w(literal);
        if (s.compare(i, w.size(), w) != 0) return false;
        i += w.size();
        return true;
    }

    bool digits() {
        const std::size_t start = i;
        while (i < s.size() && s[i] >= '0' && s[i] <= '9') ++i;
        return i > start;
    }

    bool number(Json& out) {
        const std::size_t start = i;
        if (s[i] == '-') ++i;
        if (i < s.size() && s[i] == '0') ++i;
        else if (!digits()) return false;
        if (i < s.size() && s[i] == '.') {
            ++i;
            if (!digits()) return false;
        }
        if (i < s.size() && (s[i] == 'e' || s[i] == 'E')) {
            ++i;
            if (i < s.size() && (s[i] == '+' || s[i] == '-')) ++i;
            if (!digits()) return false;
        }
        out.type = Json::Number;
        out.text = s.substr(start, i - start);
        return true;
    }

    bool hex4(std::uint32_t& out) {
        if (s.size() - i < 4) return false;
        out = 0;
        for (int n = 0; n < 4; ++n) {
            const char c = s[i++];
            out <<= 4;
            if (c >= '0' && c <= '9') out |= static_cast<std::uint32_t>(c - '0');
            else if (c >= 'a' && c <= 'f') out |= static_cast<std::uint32_t>(c - 'a' + 10);
            else if (c >= 'A' && c <= 'F') out |= static_cast<std::uint32_t>(c - 'A' + 10);
            else return false;
        }
        return true;
    }

    static void utf8(std::string& out, std::uint32_t cp) {
        auto put = [&out](std::uint32_t byte) { out += static_cast<char>(byte); };
        if (cp < 0x80) {
            put(cp);
        } else if (cp < 0x800) {
            put(0xC0 | (cp >> 6));
            put(0x80 | (cp & 0x3F));
        } else if (cp < 0x10000) {
            put(0xE0 | (cp >> 12));
            put(0x80 | ((cp >> 6) & 0x3F));
            put(0x80 | (cp & 0x3F));
        } else {
            put(0xF0 | (cp >> 18));
            put(0x80 | ((cp >> 12) & 0x3F));
            put(0x80 | ((cp >> 6) & 0x3F));
            put(0x80 | (cp & 0x3F));
        }
    }

    bool string(std::string& out) {
        if (!eat('"')) return false;
        while (i < s.size()) {
            const char c = s[i++];
            if (c == '"') return true;
            if (static_cast<unsigned char>(c) < 0x20) return false;
            if (c != '\\') {
                out += c;
                continue;
            }
            if (i >= s.size()) return false;
            const char e = s[i++];
            if (e == '"' || e == '\\' || e == '/') out += e;
            else if (e == 'b') out += '\b';
            else if (e == 'f') out += '\f';
            else if (e == 'n') out += '\n';
            else if (e == 'r') out += '\r';
            else if (e == 't') out += '\t';
            else if (e == 'u') {
                std::uint32_t cp = 0;
                if (!hex4(cp)) return false;
                if (cp >= 0xD800 && cp <= 0xDBFF) {
                    std::uint32_t low = 0;
                    if (!word("\\u") || !hex4(low) || low < 0xDC00 || low > 0xDFFF) return false;
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                } else if (cp >= 0xDC00 && cp <= 0xDFFF) {
                    return false;
                }
                utf8(out, cp);
            } else {
                return false;
            }
        }
        return false;
    }

    bool value(Json& out, int depth) {
        space();
        if (i >= s.size() || depth > 16) return false;
        const char c = s[i];
        if (c == '"') {
            out.type = Json::String;
            return string(out.text);
        }
        if (c == '{') {
            ++i;
            out.type = Json::Object;
            if (eat('}')) return true;
            do {
                std::string key;
                Json child;
                if (!string(key) || out.get(key) || !eat(':') || !value(child, depth + 1)) return false;
                out.fields.emplace_back(std::move(key), std::move(child));
            } while (eat(','));
            return eat('}');
        }
        if (c == '[') {
            ++i;
            out.type = Json::Array;
            if (eat(']')) return true;
            do {
                Json child;
                if (!value(child, depth + 1)) return false;
                out.items.push_back(std::move(child));
            } while (eat(','));
            return eat(']');
        }
        if (word("null")) return true;
        if (word("true") || word("false")) {
            out.type = Json::Bool;
            out.flag = c == 't';
            return true;
        }
        return number(out);
    }
};

struct Point {
    std::int32_t x = 0;
    std::int32_t y = 0;
};

struct Rect {
    std::int32_t x = 0;
    std::int32_t y = 0;
    std::uint32_t w = 0;
    std::uint32_t h = 0;
};

template <typename T>
struct Maybe {
    bool present = false;
    T value{};
};

struct GuideStep {
    std::uint32_t index = 0;
    std::uint32_t total = 0;
    std::string target_ref;
    Rect rect;
    std::string title;
    std::string hint;
    std::string advance_on = "click_in_rect";
};

struct OverlayCommand {
    enum Kind { Show, Summon, Dismiss, VoiceState, Guide, Hide, Quit };
    Kind kind = Hide;
    Maybe<Rect> display;
    Maybe<Rect> window;
    Maybe<Rect> target;
    Maybe<Point> cursor;
    Maybe<Point> gaze;
    Maybe<Point> at;
    Maybe<std::uint8_t> audio_level;
    bool click_ripple = false;
    std::string phase = "observing";
    std::string label;
    std::uint64_t elapsed_ms = 0;
    std::string voice_state;
    GuideStep step;
};

namespace detail {

inline bool integer(const Json* json, long long min, long long max, long long& out) {
    if (!json || json->type != Json::Number) return false;
    const std::string& t = json->text;
    if (t.find_first_of(".eE") != std::string::npos || t.size() > 18) return false;
    out = std::strtoll(t.c_str(), nullptr, 10);
    return out >= min && out <= max;
}

template <typename T>
bool number(const Json* json, long long min, long long max, T& out) {
    long long raw = 0;
    if (!integer(json, min, max, raw)) return false;
    out = static_cast<T>(raw);
    return true;
}

inline bool point(const Json& json, Point& out) {
    return json.type == Json::Object && number(json.get("x"), INT32_MIN, INT32_MAX, out.x) &&
           number(json.get("y"), INT32_MIN, INT32_MAX, out.y);
}

inline bool rect(const Json& json, Rect& out) {
    return json.type == Json::Object && number(json.get("x"), INT32_MIN, INT32_MAX, out.x) &&
           number(json.get("y"), INT32_MIN, INT32_MAX, out.y) && number(json.get("w"), 0, UINT32_MAX, out.w) &&
           number(json.get("h"), 0, UINT32_MAX, out.h);
}

template <typename T>
bool optional(const Json& object, const char* key, bool (*read)(const Json&, T&), Maybe<T>& out) {
    const Json* json = object.get(key);
    if (!json || json->type == Json::Null) return true;
    out.present = read(*json, out.value);
    return out.present;
}

inline bool text(const Json& object, const char* key, std::string& out, bool required) {
    const Json* json = object.get(key);
    if (!json) return !required;
    if (json->type != Json::String) return false;
    out = json->text;
    return true;
}

inline bool one_of(const std::string& value, std::initializer_list<const char*> allowed) {
    for (const char* candidate : allowed)
        if (value == candidate) return true;
    return false;
}

inline bool guide_step(const Json* json, GuideStep& out) {
    if (!json || json->type != Json::Object) return false;
    const Json* area = json->get("rect");
    const Json* ref = json->get("target_ref");
    if (ref && ref->type != Json::Null && !text(*json, "target_ref", out.target_ref, false)) return false;
    return number(json->get("index"), 0, UINT32_MAX, out.index) && number(json->get("total"), 0, UINT32_MAX, out.total) &&
           area && rect(*area, out.rect) && text(*json, "title", out.title, true) && text(*json, "hint", out.hint, true) &&
           text(*json, "advance_on", out.advance_on, false) &&
           one_of(out.advance_on, {"click_in_rect", "tree_changed", "manual_next"});
}

}

inline bool parse_command(const std::string& line, OverlayCommand& out) {
    Json root;
    if (line.size() > kMaxLine || !JsonReader(line).document(root) || root.type != Json::Object) return false;
    std::string type;
    if (!detail::text(root, "type", type, true)) return false;
    OverlayCommand cmd;
    if (type == "show" || type == "guide") {
        cmd.kind = type == "show" ? OverlayCommand::Show : OverlayCommand::Guide;
        if (!detail::optional(root, "display", detail::rect, cmd.display) || !cmd.display.present) return false;
    }
    if (type == "show") {
        const Json* ripple = root.get("click_ripple");
        if (ripple && ripple->type != Json::Bool) return false;
        cmd.click_ripple = ripple && ripple->flag;
        if (!detail::optional(root, "window", detail::rect, cmd.window) ||
            !detail::optional(root, "target", detail::rect, cmd.target) ||
            !detail::optional(root, "cursor", detail::point, cmd.cursor) ||
            !detail::optional(root, "gaze", detail::point, cmd.gaze) || !detail::text(root, "phase", cmd.phase, false) ||
            !detail::one_of(cmd.phase, {"observing", "thinking", "acting", "skill_replay", "confirming", "done", "error"}) ||
            !detail::text(root, "label", cmd.label, false))
            return false;
        if (root.get("elapsed_ms") && !detail::number(root.get("elapsed_ms"), 0, INT64_MAX, cmd.elapsed_ms)) return false;
    } else if (type == "guide") {
        if (!detail::guide_step(root.get("step"), cmd.step)) return false;
    } else if (type == "summon") {
        cmd.kind = OverlayCommand::Summon;
        if (!detail::optional(root, "display", detail::rect, cmd.display) ||
            !detail::optional(root, "at", detail::point, cmd.at))
            return false;
    } else if (type == "voice_state") {
        cmd.kind = OverlayCommand::VoiceState;
        if (!detail::text(root, "state", cmd.voice_state, true) ||
            !detail::one_of(cmd.voice_state, {"idle", "listening", "speaking", "thinking", "muted"}))
            return false;
        const Json* level = root.get("audio_level");
        if (level && level->type != Json::Null) {
            if (!detail::number(level, 0, 255, cmd.audio_level.value)) return false;
            cmd.audio_level.present = true;
        }
    } else if (type == "dismiss") {
        cmd.kind = OverlayCommand::Dismiss;
    } else if (type == "hide") {
        cmd.kind = OverlayCommand::Hide;
    } else if (type == "quit") {
        cmd.kind = OverlayCommand::Quit;
    } else {
        return false;
    }
    out = std::move(cmd);
    return true;
}

class LineBuffer {
public:
    std::vector<std::string> feed(const char* data, std::size_t size) {
        std::vector<std::string> lines;
        for (std::size_t n = 0; n < size; ++n) {
            if (data[n] == '\n') {
                if (!overflow) lines.push_back(pending);
                pending.clear();
                overflow = false;
            } else if (pending.size() < kMaxLine) {
                pending += data[n];
            } else {
                overflow = true;
            }
        }
        return lines;
    }

private:
    std::string pending;
    bool overflow = false;
};

struct Url {
    std::string scheme;
    std::string host;
    int port = 0;
};

inline bool clean_url(const std::string& url) {
    for (const char c : url) {
        const auto u = static_cast<unsigned char>(c);
        if (u <= 0x20 || u == 0x7F || c == '"' || c == '\'' || c == '`' || c == '\\') return false;
    }
    return !url.empty() && url.size() <= 8192;
}

inline std::string lower(std::string value) {
    for (char& c : value)
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
    return value;
}

inline bool parse_http_url(const std::string& url, Url& out) {
    const std::size_t mark = url.find("://");
    if (!clean_url(url) || mark == std::string::npos) return false;
    Url parsed;
    parsed.scheme = lower(url.substr(0, mark));
    if (parsed.scheme != "http" && parsed.scheme != "https") return false;
    const std::size_t start = mark + 3;
    const std::string authority = url.substr(start, url.find_first_of("/?#", start) - start);
    if (authority.empty() || authority.find('@') != std::string::npos) return false;
    std::size_t host_end = authority.find(':');
    if (authority[0] == '[') {
        const std::size_t close = authority.find(']');
        if (close == std::string::npos) return false;
        host_end = close + 1 < authority.size() ? close + 1 : std::string::npos;
        if (host_end != std::string::npos && authority[host_end] != ':') return false;
    }
    parsed.host = lower(authority.substr(0, host_end));
    if (parsed.host.empty()) return false;
    parsed.port = parsed.scheme == "http" ? 80 : 443;
    if (host_end != std::string::npos) {
        const std::string port = authority.substr(host_end + 1);
        if (port.empty() || port.size() > 5 || port.find_first_not_of("0123456789") != std::string::npos) return false;
        parsed.port = std::atoi(port.c_str());
        if (parsed.port < 1 || parsed.port > 65535) return false;
    }
    out = parsed;
    return true;
}

inline bool loopback_host(const std::string& host) {
    if (host == "localhost" || host == "[::1]") return true;
    int part = 0, value = 0, count = 0;
    for (std::size_t n = 0; n <= host.size(); ++n) {
        if (n == host.size() || host[n] == '.') {
            if (count == 0 || value > 255 || (part == 0 && value != 127)) return false;
            ++part;
            value = count = 0;
        } else if (host[n] >= '0' && host[n] <= '9' && count < 3) {
            if (count > 0 && value == 0) return false;
            value = value * 10 + (host[n] - '0');
            ++count;
        } else {
            return false;
        }
    }
    return part == 4;
}

inline bool is_loopback_url(const std::string& url) {
    Url parsed;
    return parse_http_url(url, parsed) && loopback_host(parsed.host);
}

inline bool same_origin(const std::string& url, const std::string& home) {
    Url a, b;
    return parse_http_url(url, a) && parse_http_url(home, b) && a.scheme == b.scheme && a.host == b.host && a.port == b.port;
}

inline bool openable_url(const std::string& url) {
    Url parsed;
    if (parse_http_url(url, parsed)) return true;
    return clean_url(url) && url.size() > 7 && lower(url.substr(0, 7)) == "mailto:";
}

struct HudConfig {
    std::string url = kDefaultUrl;
    int width = 440;
    int height = 560;
};

inline HudConfig load_config(const Env& env, const std::vector<std::string>& args = {}) {
    HudConfig config;
    const std::string url = env("STARFALL_HUD_URL");
    if (is_loopback_url(url)) config.url = url;
    for (std::size_t n = 0; n + 1 < args.size(); ++n)
        if (args[n] == "--url" && is_loopback_url(args[++n])) config.url = args[n];
    return config;
}

inline bool overlay_disabled(const Env& env) {
    const std::string value = env("STARFALL_NO_OVERLAY");
    return detail::one_of(value, {"1", "true", "TRUE", "yes", "YES"});
}

enum class Session { X11, Wayland, Headless };

inline Session detect_session(const Env& env) {
    if (!env("WAYLAND_DISPLAY").empty()) return Session::Wayland;
    if (env("DISPLAY").empty()) return Session::Headless;
    return lower(env("XDG_SESSION_TYPE")) == "wayland" ? Session::Wayland : Session::X11;
}

inline const char* session_name(Session session) {
    if (session == Session::Wayland) return "wayland";
    return session == Session::X11 ? "x11" : "headless";
}

inline bool atspi_expected(const Env& env) {
    if (env("NO_AT_BRIDGE") == "1") return false;
    return !env("AT_SPI_BUS_ADDRESS").empty() || !env("DBUS_SESSION_BUS_ADDRESS").empty() ||
           !env("XDG_RUNTIME_DIR").empty();
}

inline std::vector<std::string> atspi_address_command() {
    return {"gdbus",         "call",     "--session",
            "--dest",        "org.a11y.Bus",
            "--object-path", "/org/a11y/bus",
            "--method",      "org.a11y.Bus.GetAddress",
            "--timeout",     "2"};
}

inline std::string parse_atspi_address(const std::string& reply) {
    const std::size_t open = reply.find("('");
    if (open == std::string::npos) return "";
    const std::size_t close = reply.find('\'', open + 2);
    if (close == std::string::npos) return "";
    return reply.substr(open + 2, close - open - 2);
}

inline std::string js_string(const std::string& value) {
    std::string out = "'";
    for (std::size_t n = 0; n < value.size(); ++n) {
        const char c = value[n];
        if (c == '\\' || c == '\'') {
            out += '\\';
            out += c;
        } else if (c == '\n') {
            out += "\\n";
        } else if (c == '\r') {
            out += "\\r";
        } else if (value.compare(n, 3, "\xE2\x80\xA8") == 0 || value.compare(n, 3, "\xE2\x80\xA9") == 0) {
            out += value[n + 2] == '\xA8' ? "\\u2028" : "\\u2029";
            n += 2;
        } else {
            out += c;
        }
    }
    return out + "'";
}

inline std::string event_script(const std::string& line) {
    return "window.dispatchEvent(new CustomEvent('starfall:overlay',{detail:JSON.parse(" + js_string(line) + ")}));";
}

inline std::string secret_script(const std::string& secret, const std::string& home) {
    return "if(location.origin===new URL(" + js_string(home) +
           ").origin)Object.defineProperty(window,'STARFALL_SECRET',{value:" + js_string(secret) + "});";
}

inline const char* visibility_script(bool visible) {
    return visible ? "window.__starfallVisible && window.__starfallVisible(true);"
                   : "window.__starfallVisible && window.__starfallVisible(false);";
}

}
