#pragma once
#include <algorithm>
#include <cerrno>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <functional>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace sfo {

struct Json {
    enum Type { Null, Bool, Number, String, Array, Object };
    Type type = Null;
    bool boolean = false;
    double number = 0;
    std::string text;
    std::vector<Json> items;
    std::vector<std::pair<std::string, Json>> fields;

    const Json* get(const char* key) const {
        for (const auto& field : fields)
            if (field.first == key) return &field.second;
        return nullptr;
    }
};

inline void append_utf8(std::string& out, std::uint32_t c) {
    if (c < 0x80) {
        out += static_cast<char>(c);
    } else if (c < 0x800) {
        out += static_cast<char>(0xC0 | (c >> 6));
        out += static_cast<char>(0x80 | (c & 0x3F));
    } else if (c < 0x10000) {
        out += static_cast<char>(0xE0 | (c >> 12));
        out += static_cast<char>(0x80 | ((c >> 6) & 0x3F));
        out += static_cast<char>(0x80 | (c & 0x3F));
    } else {
        out += static_cast<char>(0xF0 | (c >> 18));
        out += static_cast<char>(0x80 | ((c >> 12) & 0x3F));
        out += static_cast<char>(0x80 | ((c >> 6) & 0x3F));
        out += static_cast<char>(0x80 | (c & 0x3F));
    }
}

inline std::size_t utf8_length(const std::string& s, std::size_t i) {
    const auto lead = static_cast<unsigned char>(s[i]);
    std::size_t n = 0;
    std::uint32_t c = 0, least = 0;
    if (lead < 0x80) return 1;
    if ((lead & 0xE0) == 0xC0) { n = 2; c = lead & 0x1F; least = 0x80; }
    else if ((lead & 0xF0) == 0xE0) { n = 3; c = lead & 0x0F; least = 0x800; }
    else if ((lead & 0xF8) == 0xF0) { n = 4; c = lead & 0x07; least = 0x10000; }
    else return 0;
    if (i + n > s.size()) return 0;
    for (std::size_t k = 1; k < n; ++k) {
        const auto next = static_cast<unsigned char>(s[i + k]);
        if ((next & 0xC0) != 0x80) return 0;
        c = (c << 6) | (next & 0x3F);
    }
    if (c < least || c > 0x10FFFF || (c >= 0xD800 && c <= 0xDFFF)) return 0;
    return n;
}

class JsonParser {
public:
    static bool parse(const std::string& source, Json& out) {
        for (std::size_t i = 0; i < source.size();) {
            const std::size_t n = utf8_length(source, i);
            if (!n) return false;
            i += n;
        }
        JsonParser p(source);
        out = Json();
        if (!p.value(out, 0)) return false;
        p.space();
        return p.at == source.size();
    }

private:
    explicit JsonParser(const std::string& source) : s(source) {}
    const std::string& s;
    std::size_t at = 0;

    void space() {
        while (at < s.size() && (s[at] == ' ' || s[at] == '\t' || s[at] == '\r' || s[at] == '\n')) ++at;
    }
    bool take(char c) {
        space();
        if (at < s.size() && s[at] == c) {
            ++at;
            return true;
        }
        return false;
    }
    bool word(const char* w) {
        const std::size_t n = std::strlen(w);
        if (s.compare(at, n, w) != 0) return false;
        at += n;
        return true;
    }
    bool hex4(std::uint32_t& out) {
        if (at + 4 > s.size()) return false;
        out = 0;
        for (int i = 0; i < 4; ++i) {
            const char c = s[at++];
            out <<= 4;
            if (c >= '0' && c <= '9') out |= static_cast<std::uint32_t>(c - '0');
            else if (c >= 'a' && c <= 'f') out |= static_cast<std::uint32_t>(c - 'a' + 10);
            else if (c >= 'A' && c <= 'F') out |= static_cast<std::uint32_t>(c - 'A' + 10);
            else return false;
        }
        return true;
    }
    bool string(std::string& out) {
        if (!take('"')) return false;
        while (at < s.size()) {
            const char c = s[at++];
            if (c == '"') return true;
            if (static_cast<unsigned char>(c) < 0x20) return false;
            if (c != '\\') {
                out += c;
                continue;
            }
            if (at >= s.size()) return false;
            const char e = s[at++];
            switch (e) {
                case '"': case '\\': case '/': out += e; break;
                case 'b': out += '\b'; break;
                case 'f': out += '\f'; break;
                case 'n': out += '\n'; break;
                case 'r': out += '\r'; break;
                case 't': out += '\t'; break;
                case 'u': {
                    std::uint32_t code = 0, low = 0;
                    if (!hex4(code) || (code >= 0xDC00 && code <= 0xDFFF)) return false;
                    if (code >= 0xD800 && code <= 0xDBFF) {
                        if (!word("\\u") || !hex4(low) || low < 0xDC00 || low > 0xDFFF) return false;
                        code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                    }
                    append_utf8(out, code);
                    break;
                }
                default: return false;
            }
        }
        return false;
    }
    bool digits() {
        const std::size_t from = at;
        while (at < s.size() && s[at] >= '0' && s[at] <= '9') ++at;
        return at > from;
    }
    bool number(double& out) {
        const std::size_t from = at;
        if (at < s.size() && s[at] == '-') ++at;
        if (at < s.size() && s[at] == '0') ++at;
        else if (!digits()) return false;
        if (at < s.size() && s[at] == '.') {
            ++at;
            if (!digits()) return false;
        }
        if (at < s.size() && (s[at] == 'e' || s[at] == 'E')) {
            ++at;
            if (at < s.size() && (s[at] == '+' || s[at] == '-')) ++at;
            if (!digits()) return false;
        }
        out = std::strtod(s.substr(from, at - from).c_str(), nullptr);
        return std::isfinite(out);
    }
    bool value(Json& out, int depth) {
        if (depth > 32) return false;
        space();
        if (at >= s.size()) return false;
        if (s[at] == '"') {
            out.type = Json::String;
            return string(out.text);
        }
        if (take('{')) {
            out.type = Json::Object;
            if (take('}')) return true;
            do {
                std::string key;
                Json child;
                if (!string(key) || !take(':') || !value(child, depth + 1) || out.get(key.c_str())) return false;
                out.fields.emplace_back(std::move(key), std::move(child));
                if (out.fields.size() > 256) return false;
            } while (take(','));
            return take('}');
        }
        if (take('[')) {
            out.type = Json::Array;
            if (take(']')) return true;
            do {
                Json child;
                if (!value(child, depth + 1)) return false;
                out.items.push_back(std::move(child));
                if (out.items.size() > 4096) return false;
            } while (take(','));
            return take(']');
        }
        if (word("null")) return true;
        if (word("true") || word("false")) {
            out.type = Json::Bool;
            out.boolean = s[at - 2] == 'u';
            return true;
        }
        out.type = Json::Number;
        return number(out.number);
    }
};

struct Vec2 {
    double x = 0, y = 0;
};
inline Vec2 operator+(Vec2 a, Vec2 b) { return {a.x + b.x, a.y + b.y}; }
inline Vec2 operator-(Vec2 a, Vec2 b) { return {a.x - b.x, a.y - b.y}; }
inline Vec2 operator*(Vec2 a, double k) { return {a.x * k, a.y * k}; }
inline Vec2 rounded(Vec2 a) { return {std::round(a.x), std::round(a.y)}; }

struct Area {
    double x = 0, y = 0, w = 0, h = 0;
    double right() const { return x + w; }
    double bottom() const { return y + h; }
    Vec2 corner() const { return {x, y}; }
    Vec2 center() const { return {x + w * 0.5, y + h * 0.5}; }
    Area grown(double by) const { return {x - by, y - by, w + by * 2, h + by * 2}; }
    Area moved(Vec2 by) const { return {x + by.x, y + by.y, w, h}; }
    Area scaled(double k) const { return {x * k, y * k, w * k, h * k}; }
    Area clipped(const Area& to) const {
        const double left = std::min(std::max(x, to.x), to.right());
        const double top = std::min(std::max(y, to.y), to.bottom());
        return {left, top, std::min(std::max(right(), left), to.right()) - left,
                std::min(std::max(bottom(), top), to.bottom()) - top};
    }
    Area held_in(const Area& outer) const {
        return {std::max(std::min(x, outer.right() - w), outer.x), std::max(std::min(y, outer.bottom() - h), outer.y), w, h};
    }
    double shared(const Area& o) const {
        return std::max(0.0, std::min(right(), o.right()) - std::max(x, o.x)) *
               std::max(0.0, std::min(bottom(), o.bottom()) - std::max(y, o.y));
    }
    bool contains(const Area& o) const {
        return o.x >= x && o.y >= y && o.right() <= right() && o.bottom() <= bottom();
    }
};

struct Display {
    Area area;
    double unit = 1;
};
inline bool operator==(const Display& a, const Display& b) {
    return a.area.x == b.area.x && a.area.y == b.area.y && a.area.w == b.area.w && a.area.h == b.area.h && a.unit == b.unit;
}

constexpr std::uint32_t kPeriwinkle = 0xd6a43a;
constexpr std::uint32_t kPeriwinkleDeep = 0xb8871c;
constexpr std::uint32_t kCoral = 0xcd7c5c;
constexpr std::uint32_t kSage = 0xa8bda0;

struct Curve {
    Vec2 control, end;
};
struct Star {
    Vec2 start;
    Curve curves[4];
};

constexpr double kStarSize = 32;
const Vec2 kStarCenter{16, 16};
const Area kStarBody{-3, -3, 38, 38};

inline Star star_outline() {
    const double c = kStarSize / 2;
    const double pinch = 3.5;
    Star star;
    star.start = {0, 0};
    star.curves[0] = {{c, c - pinch * 2}, {kStarSize, 0}};
    star.curves[1] = {{c + pinch * 2, c}, {kStarSize, kStarSize}};
    star.curves[2] = {{c, c + pinch * 2}, {0, kStarSize}};
    star.curves[3] = {{c - pinch * 2, c}, {0, 0}};
    return star;
}

enum class Phase { Observing, Thinking, Acting, SkillReplay, Confirming, Done, Error };
enum class Voice { Idle, Listening, Thinking, Speaking, Guiding, Muted };
inline bool lively(Voice v) { return v != Voice::Idle && v != Voice::Muted; }
enum class Advance { ClickInRect, TreeChanged, ManualNext };
enum class CommandKind { Show, Summon, Dismiss, VoiceState, Guide, Hide, Quit, Annotate, ClearAnnotations };
using Kind = CommandKind;

inline constexpr std::uintptr_t kInputMarker = 0x5346414cu;
inline constexpr wchar_t kStopEvent[] = L"Local\\StarfallStopInput";

class DoubleEscDetector {
public:
    static constexpr double kWindow = 0.4;
    bool on_key_down(std::uint32_t vk, double now_sec) {
        const bool trigger = vk == 0x1B && last && now_sec >= *last && now_sec <= *last + kWindow;
        if (vk == 0x1B && !trigger) last = now_sec;
        else last.reset();
        return trigger;
    }

private:
    std::optional<double> last;
};

inline std::uint32_t parse_hex_rgba(const std::string& hex, std::uint32_t fallback_argb) {
    if ((hex.size() != 7 && hex.size() != 9) || hex.front() != '#') return fallback_argb;
    std::uint32_t value = 0;
    for (std::size_t i = 1; i < hex.size(); ++i) {
        const char c = hex[i];
        value <<= 4;
        if (c >= '0' && c <= '9') value |= static_cast<unsigned>(c - '0');
        else if (c >= 'a' && c <= 'f') value |= static_cast<unsigned>(c - 'a' + 10);
        else if (c >= 'A' && c <= 'F') value |= static_cast<unsigned>(c - 'A' + 10);
        else return fallback_argb;
    }
    return hex.size() == 7 ? 0xff000000u | value : (value >> 8) | (value << 24);
}

struct Rect {
    std::int32_t x = 0, y = 0;
    std::uint32_t w = 0, h = 0;
    Area area() const { return {double(x), double(y), double(w), double(h)}; }
};

enum class AnnotationKind { Circle, Arrow, Box, Text };

struct Annotation {
    AnnotationKind kind = AnnotationKind::Circle;
    std::optional<Rect> rect;
    std::optional<Vec2> from, to, point;
    std::optional<std::string> text;
    std::string color = "#d6a43a", bg_color = "#111827cc";
};

struct GuideStep {
    std::uint32_t index = 0, total = 0;
    std::string target_ref;
    Rect rect;
    std::string title, hint;
    Advance advance_on = Advance::ManualNext;
};

struct Command {
    Kind kind = Kind::Hide;
    bool has_display = false, has_window = false, has_target = false, has_cursor = false, has_at = false, has_gaze = false;
    Rect display, window, target;
    Vec2 cursor, at, gaze;
    bool click_ripple = false;
    Phase phase = Phase::Observing;
    std::string label;
    std::uint64_t elapsed_ms = 0;
    Voice voice = Voice::Idle;
    bool has_level = false;
    double level = 0;
    GuideStep step;
    std::vector<Annotation> items;
    std::uint32_t ttl_ms = 4000;
};

namespace read {

inline bool integer(const Json* j, double least, double most, double& out) {
    if (!j || j->type != Json::Number || j->number != std::floor(j->number) || j->number < least || j->number > most) return false;
    out = j->number;
    return true;
}
inline bool text(const Json* j, std::string& out) {
    if (!j || j->type != Json::String) return false;
    out = j->text;
    return true;
}
inline bool point(const Json& j, Vec2& out) {
    return j.type == Json::Object && integer(j.get("x"), INT32_MIN, INT32_MAX, out.x) &&
           integer(j.get("y"), INT32_MIN, INT32_MAX, out.y);
}
inline bool rect(const Json& j, Rect& out) {
    double x = 0, y = 0, w = 0, h = 0;
    if (j.type != Json::Object || !integer(j.get("x"), INT32_MIN, INT32_MAX, x) || !integer(j.get("y"), INT32_MIN, INT32_MAX, y) ||
        !integer(j.get("w"), 0, UINT32_MAX, w) || !integer(j.get("h"), 0, UINT32_MAX, h))
        return false;
    out = {static_cast<std::int32_t>(x), static_cast<std::int32_t>(y), static_cast<std::uint32_t>(w), static_cast<std::uint32_t>(h)};
    return true;
}
template <class T, class Read>
bool optional(const Json& j, const char* key, T& out, bool& present, Read reader) {
    const Json* found = j.get(key);
    present = found && found->type != Json::Null;
    return !present || reader(*found, out);
}
template <class E, std::size_t N>
bool name(const Json* j, const char* const (&names)[N], E& out) {
    if (!j || j->type != Json::String) return false;
    for (std::size_t i = 0; i < N; ++i)
        if (j->text == names[i]) {
            out = static_cast<E>(i);
            return true;
        }
    return false;
}

}

inline bool parse_annotation(const Json& j, Annotation& item) {
    static const char* const names[] = {"circle", "arrow", "box", "text"};
    const auto field = [&](const char* key, auto& value, auto reader) {
        const Json* found = j.get(key);
        return !found || found->type == Json::Null || reader(*found, value.emplace());
    };
    if (!read::name(j.get("kind"), names, item.kind) || !field("rect", item.rect, read::rect) ||
        !field("from", item.from, read::point) || !field("to", item.to, read::point) ||
        !field("point", item.point, read::point) ||
        !field("text", item.text, [](const Json& v, std::string& t) { return read::text(&v, t); }) ||
        (j.get("color") && !read::text(j.get("color"), item.color)) ||
        (j.get("bg_color") && !read::text(j.get("bg_color"), item.bg_color))) return false;
    switch (item.kind) {
        case AnnotationKind::Circle: return item.rect || item.point;
        case AnnotationKind::Box: return item.rect.has_value();
        case AnnotationKind::Arrow: return item.from && item.to;
        case AnnotationKind::Text: return item.text && (item.point || item.rect);
    }
    return false;
}

inline bool parse_command(const std::string& line, Command& out) {
    static const char* const kinds[] = {"show", "summon", "dismiss", "voice_state", "guide", "hide", "quit",
                                        "annotate", "clear_annotations"};
    static const char* const phases[] = {"observing", "thinking", "acting", "skill_replay", "confirming", "done", "error"};
    static const char* const voices[] = {"idle", "listening", "thinking", "speaking", "guiding", "muted"};
    static const char* const advances[] = {"click_in_rect", "tree_changed", "manual_next"};
    Json j;
    out = Command();
    if (!JsonParser::parse(line, j) || j.type != Json::Object || !read::name(j.get("type"), kinds, out.kind)) return false;
    switch (out.kind) {
        case Kind::Annotate: {
            const Json* display = j.get("display");
            const Json* items = j.get("items");
            double ttl = out.ttl_ms;
            if (!display || !read::rect(*display, out.display) || !items || items->type != Json::Array ||
                (j.get("ttl_ms") && !read::integer(j.get("ttl_ms"), 0, UINT32_MAX, ttl))) return false;
            out.has_display = true;
            out.ttl_ms = static_cast<std::uint32_t>(ttl);
            for (const auto& item : items->items)
                if (!parse_annotation(item, out.items.emplace_back())) return false;
            return true;
        }
        case Kind::Show: {
            const Json* display = j.get("display");
            if (!display || !read::rect(*display, out.display) || !read::name(j.get("phase"), phases, out.phase) ||
                !read::text(j.get("label"), out.label))
                return false;
            out.has_display = true;
            if (const Json* click = j.get("click_ripple")) {
                if (click->type != Json::Bool) return false;
                out.click_ripple = click->boolean;
            }
            if (const Json* elapsed = j.get("elapsed_ms")) {
                double ms = 0;
                if (!read::integer(elapsed, 0, 9007199254740992.0, ms)) return false;
                out.elapsed_ms = static_cast<std::uint64_t>(ms);
            }
            return read::optional(j, "window", out.window, out.has_window, read::rect) &&
                   read::optional(j, "target", out.target, out.has_target, read::rect) &&
                   read::optional(j, "cursor", out.cursor, out.has_cursor, read::point) &&
                   read::optional(j, "gaze", out.gaze, out.has_gaze, read::point);
        }
        case Kind::Summon:
            return read::optional(j, "display", out.display, out.has_display, read::rect) &&
                   read::optional(j, "at", out.at, out.has_at, read::point);
        case Kind::VoiceState: {
            if (!read::name(j.get("state"), voices, out.voice)) return false;
            const Json* level = j.get("audio_level");
            out.has_level = level && level->type != Json::Null;
            if (out.has_level) {
                if (level->type != Json::Number) return false;
                out.level = std::min(std::max(level->number > 1.0 ? level->number / 100.0 : level->number, 0.0), 1.0);
            }
            return true;
        }
        case Kind::Guide: {
            const Json* display = j.get("display");
            const Json* step = j.get("step");
            double index = 0, total = 0;
            bool has_ref = false;
            if (!display || !read::rect(*display, out.display) || !step || step->type != Json::Object) return false;
            out.has_display = true;
            const Json* rect = step->get("rect");
            if (!read::integer(step->get("index"), 0, UINT32_MAX, index) || !read::integer(step->get("total"), 0, UINT32_MAX, total) ||
                !rect || !read::rect(*rect, out.step.rect) || !read::text(step->get("title"), out.step.title) ||
                !read::text(step->get("hint"), out.step.hint) || !read::name(step->get("advance_on"), advances, out.step.advance_on))
                return false;
            out.step.index = static_cast<std::uint32_t>(index);
            out.step.total = static_cast<std::uint32_t>(total);
            return read::optional(*step, "target_ref", out.step.target_ref, has_ref,
                                  [](const Json& v, std::string& s) { return read::text(&v, s); });
        }
        default:
            return true;
    }
}

class CommandQueue {
public:
    static constexpr std::size_t kCapacity = 256;

    void push(Command command) {
        if (quitting) return;
        if (command.kind == Kind::Quit) {
            quitting = true;
            items.clear();
        } else if (command.kind == Kind::Dismiss || command.kind == Kind::Hide) {
            items.clear();
        } else if (!items.empty() && items.back().kind == command.kind &&
                   (command.kind == Kind::VoiceState || command.kind == Kind::Guide || command.kind == Kind::Annotate ||
                    (command.kind == Kind::Show && !items.back().click_ripple))) {
            items.back() = std::move(command);
            return;
        }
        if (items.size() >= kCapacity) evict();
        items.push_back(std::move(command));
    }
    bool pop(Command& out) {
        if (items.empty()) return false;
        out = std::move(items.front());
        items.pop_front();
        return true;
    }
    std::size_t size() const { return items.size(); }

private:
    std::deque<Command> items;
    bool quitting = false;

    void evict() {
        for (const Kind stale : {Kind::VoiceState, Kind::Show})
            for (auto it = items.begin(); it != items.end(); ++it)
                if (it->kind == stale) {
                    items.erase(it);
                    return;
                }
        for (auto it = items.begin(); it != items.end(); ++it)
            if (it->kind != Kind::Dismiss && it->kind != Kind::Hide) {
                items.erase(it);
                return;
            }
        items.pop_front();
    }
};

enum class Font { Title, Hint, Progress };
using Measure = std::function<double(const std::string&, Font)>;

struct Line {
    std::string text;
    double width = 0;
};

inline std::string tidy(const std::string& text) {
    std::string out;
    bool gap = false;
    for (const char c : text) {
        if (static_cast<unsigned char>(c) <= 0x20 || c == 0x7F) {
            gap = !out.empty();
            continue;
        }
        if (gap) out += ' ';
        gap = false;
        out += c;
    }
    return out;
}

inline std::size_t glyph_end(const std::string& s, std::size_t i) {
    return i + std::max<std::size_t>(1, utf8_length(s, i));
}

inline std::vector<Line> wrap(const std::string& source, Font font, double limit, std::size_t most, const Measure& measure) {
    std::vector<Line> lines;
    std::string text = tidy(source.substr(0, 2048));
    while (!text.empty() && !utf8_length(text, text.size() - 1)) {
        std::size_t lead = text.size() - 1;
        while (lead > 0 && (static_cast<unsigned char>(text[lead]) & 0xC0) == 0x80) --lead;
        if (utf8_length(text, lead) == text.size() - lead) break;
        text.erase(lead);
    }
    std::size_t at = 0;
    while (at < text.size() && lines.size() < most) {
        std::size_t fit = at, space = std::string::npos;
        for (std::size_t next = at; next < text.size();) {
            next = glyph_end(text, next);
            if (measure(text.substr(at, next - at), font) > limit && fit > at) break;
            fit = next;
            if (fit < text.size() && text[fit] == ' ') space = fit;
        }
        if (fit < text.size() && text[fit] != ' ' && space != std::string::npos) fit = space;
        std::string row = text.substr(at, fit - at);
        at = fit;
        while (at < text.size() && text[at] == ' ') ++at;
        lines.push_back({row, measure(row, font)});
    }
    if (at < text.size() && !lines.empty()) {
        std::string kept = lines.back().text;
        const std::string dots = "\xE2\x80\xA6";
        while (!kept.empty() && measure(kept + dots, font) > limit) {
            std::size_t last = kept.size() - 1;
            while (last > 0 && (static_cast<unsigned char>(kept[last]) & 0xC0) == 0x80) --last;
            kept.erase(last);
        }
        lines.back() = {kept + dots, measure(kept + dots, font)};
    }
    return lines;
}

struct Card {
    std::vector<Line> title, hint;
    Line progress;
    Font title_font = Font::Title;
    Vec2 size;
    bool empty() const { return title.empty(); }
};

struct Layout {
    Vec2 tip;
    bool has_halo = false;
    Area halo;
    Vec2 card_at;
    Card card;
};

constexpr double kCardLine = 22, kCardTitleGap = 4, kCardPadX = 16, kCardPadY = 12, kCardAsideGap = 14;

inline double widest(const std::vector<Line>& lines) {
    double most = 0;
    for (const auto& line : lines) most = std::max(most, line.width);
    return most;
}

inline Card make_card(const GuideStep& step, Vec2 room, const Measure& measure) {
    Card card;
    std::string title = tidy(step.title), hint = tidy(step.hint);
    if (title.empty()) {
        std::swap(title, hint);
        card.title_font = Font::Hint;
    }
    if (title.empty()) return card;
    double aside = 0;
    if (step.total > 1 && step.index < step.total) {
        card.progress.text = std::to_string(step.index + 1) + "/" + std::to_string(step.total);
        card.progress.width = measure(card.progress.text, Font::Progress);
        aside = card.progress.width + kCardAsideGap;
    }
    const double widest_line = std::max(40.0, room.x - kCardPadX * 2);
    const auto rows = static_cast<std::size_t>(std::min(12.0, std::max(1.0, std::floor((room.y - kCardPadY * 2 - kCardTitleGap) / kCardLine))));
    double width = 0;
    for (const double wanted : {260.0, 340.0, 420.0}) {
        width = std::min(wanted, widest_line);
        card.title = wrap(title, card.title_font, std::max(20.0, width - aside), std::min<std::size_t>(rows, 3), measure);
        card.hint = wrap(hint, Font::Hint, width, rows - card.title.size(), measure);
        if (card.title.size() <= 2 && card.hint.size() <= 3) break;
    }
    const double gap = card.hint.empty() ? 0 : kCardTitleGap;
    card.size = {std::ceil(std::max(widest(card.title) + aside, widest(card.hint)) + kCardPadX * 2),
                 double(card.title.size() + card.hint.size()) * kCardLine + gap + kCardPadY * 2};
    return card;
}

inline Vec2 place_card(Vec2 size, const Area& target, const Area& star, const Area& safe, double gap) {
    const Vec2 spots[] = {
        {star.right() + gap, star.y}, {target.x, target.bottom() + gap}, {target.x, star.bottom() + gap},
        {target.x, target.y - gap - size.y}, {target.x - gap - size.x, target.y}, {target.right() + gap, target.y},
        {star.x - gap - size.x, star.y}, {safe.x, safe.y}, {safe.right() - size.x, safe.y},
        {safe.x, safe.bottom() - size.y}, {safe.right() - size.x, safe.bottom() - size.y},
    };
    const auto covered = [&](const Area& a) { return a.shared(star) * 4 + a.shared(target); };
    Area best{safe.x, safe.y, size.x, size.y};
    for (const Vec2 spot : spots) {
        const Area area = Area{spot.x, spot.y, size.x, size.y}.held_in(safe);
        if (covered(area) == 0) return rounded(area.corner());
        if (covered(area) < covered(best)) best = area;
    }
    return rounded(best.corner());
}

inline Layout lay_out(const Display& display, const GuideStep& step, const Measure& measure) {
    const Area screen = display.area;
    const double unit = display.unit;
    const Area asked = step.rect.area();
    const Area target = asked.clipped(screen);
    const bool on_screen = asked.x < screen.right() && asked.y < screen.bottom() && asked.right() >= screen.x && asked.bottom() >= screen.y;
    const bool covers = target.w >= screen.w * 0.9 && target.h >= screen.h * 0.9;
    Area halo = target.grown(6 * unit);
    halo = halo.grown(std::max(0.0, (30 * unit - std::min(halo.w, halo.h)) * 0.5));
    const Area safe = screen.grown(-10 * unit);
    const Vec2 tuck{3 * unit, 3 * unit};
    const Vec2 corner = Vec2{target.right(), target.bottom()} - tuck;
    const Area body = kStarBody.scaled(unit);
    Vec2 tip = body.moved(corner).held_in(screen).corner() - body.corner();
    const Vec2 inside = target.corner() + tuck;
    tip = {std::max(tip.x, inside.x), std::max(tip.y, inside.y)};
    tip = rounded({std::min(tip.x, target.right()), std::min(tip.y, target.bottom())});
    Layout layout;
    layout.tip = tip;
    layout.has_halo = on_screen && !covers;
    layout.halo = halo;
    layout.card = make_card(step, {safe.w / unit, safe.h / unit}, measure);
    if (!layout.card.empty())
        layout.card_at = place_card(layout.card.size * unit, halo, body.moved(tip), safe, 16 * unit);
    return layout;
}

inline bool is_screen(const Rect& r) {
    const auto far_away = [](std::int32_t v) { return v > 65536 || v < -65536; };
    return r.w > 0 && r.h > 0 && r.w <= 8192 && r.h <= 8192 && !far_away(r.x) && !far_away(r.y);
}

inline Vec2 held_tip(const Display& display, Vec2 tip) {
    const Area body = kStarBody.scaled(display.unit);
    return rounded(body.moved(tip).held_in(display.area.grown(-8 * display.unit)).corner() - body.corner());
}

constexpr double kVoiceHold = 2.0, kGlideTime = 0.18, kAppearTime = 0.16, kFadeTime = 0.09, kRippleTime = 0.34,
                 kGreetingTime = 0.5, kRestAfter = 4.0, kAnnotationFade = 0.18, kFastFrame = 1.0 / 120,
                 kVoiceFrame = 1.0 / 60, kCalmFrame = 1.0 / 30, kNeverWake = -1;

inline double progress(double now, double began, double lasts) {
    return std::min(std::max((now - began) / lasts, 0.0), 1.0);
}

struct Host {
    virtual Vec2 pointer() = 0;
    virtual Display display_at(Vec2 point) = 0;
    virtual double text_width(const std::string& text, Font font) = 0;

protected:
    ~Host() = default;
};

struct Ripple {
    Vec2 center;
    std::uint32_t color = kPeriwinkle;
    double began = 0, lasts = 0, from = 0, to = 0;
};

class Stage {
public:
    bool quit = false;
    bool visible = false;
    bool fading = false;
    Display display;
    Phase phase = Phase::Observing;
    Voice voice = Voice::Idle;
    double level = 0;
    bool has_level = false;
    bool guided = false;
    Layout guide;
    Ripple ripple;
    unsigned guide_generation = 0;
    std::vector<Annotation> annotations;
    double annotations_since = 0, annotations_ttl = 0;
    Display annotations_display;
    unsigned annotations_generation = 0;
    bool annotations_only = false;

    Vec2 tip(double now) const {
        const double left = 1 - progress(now, glide_began, kGlideTime);
        return to + (from - to) * std::pow(left, 5);
    }
    double opacity(double now) const {
        if (visible) return 1;
        return fading ? 1 - progress(now, faded, kFadeTime) : 0;
    }
    double grown(double now) const {
        return 1 - std::pow(1 - progress(now, since, kAppearTime), 3);
    }
    bool rippling(double now) const { return ripple.lasts > 0 && now - ripple.began < ripple.lasts; }

    void apply(const Command& c, Host& host, double now) {
        if (c.kind != Kind::Annotate && c.kind != Kind::ClearAnnotations) roused = now;
        switch (c.kind) {
            case Kind::Annotate:
                annotations = c.items;
                annotations_since = now;
                annotations_ttl = c.ttl_ms / 1000.0;
                ++annotations_generation;
                if (annotations.empty() || !c.ttl_ms) {
                    clear_annotations();
                    break;
                }
                annotations_display = resolve(c.has_display, c.display, host, host.pointer());
                if (!visible || annotations_only) {
                    display = annotations_display;
                    annotations_only = visible = true;
                    fading = false;
                }
                break;
            case Kind::ClearAnnotations: clear_annotations(); break;
            case Kind::Show: show(c, host, now); break;
            case Kind::Summon: summon(c, host, now); break;
            case Kind::Guide: start_guide(c, host, now); break;
            case Kind::VoiceState:
                voice = c.voice;
                has_level = c.has_level;
                level = c.level;
                heard = now;
                break;
            case Kind::Dismiss:
                clear_annotations();
                if (visible) {
                    fading = true;
                    faded = now;
                    from = to = tip(now);
                }
                visible = false;
                silence();
                end_session();
                break;
            case Kind::Hide:
                clear_annotations();
                silence();
                hide();
                break;
            case Kind::Quit: clear_annotations(); quit = true; break;
        }
    }

    void settle(double now) {
        if (!annotations.empty() && now >= annotations_since + annotations_ttl) clear_annotations();
        if (fading && now - faded >= kFadeTime) fading = false;
    }

    double wake(double now) {
        settle(now);
        if (fading) return kFastFrame;
        if (!visible) return kNeverWake;
        const double ann = annotation_wake(now);
        if (annotations_only) return ann;
        const auto combine = [&](double star) {
            if (star < 0) return ann;
            if (ann < 0) return star;
            return std::min(star, ann);
        };
        if (now - glide_began < kGlideTime || now - since < kAppearTime || rippling(now)) return combine(kFastFrame);
        if (voice == Voice::Listening || voice == Voice::Thinking || voice == Voice::Speaking) return combine(kVoiceFrame);
        const bool working = phase == Phase::Thinking || phase == Phase::Acting || phase == Phase::SkillReplay;
        if (working || guided || lively(voice)) return combine(kCalmFrame);
        const double left = kRestAfter - (now - roused);
        return combine(left > 0 ? std::min(kCalmFrame, left) : kNeverWake);
    }

private:
    Vec2 from, to;
    double glide_began = -1e9, since = -1e9, faded = -1e9, roused = -1e9, heard = -1e9;
    bool summoned = false;

    double annotation_wake(double now) const {
        if (annotations.empty()) return kNeverWake;
        const double remaining = annotations_since + annotations_ttl - now;
        if (remaining <= 0) return kNeverWake;
        const double fade_len = std::min(annotations_ttl, kAnnotationFade);
        const double until_fade = remaining - fade_len;
        if (until_fade > 0) return until_fade;
        return std::min(kCalmFrame, remaining);
    }

    void clear_annotations() {
        annotations.clear();
        if (annotations_only) visible = annotations_only = false;
    }

    void silence() {
        voice = Voice::Idle;
        level = 0;
        has_level = false;
    }
    void end_session() {
        summoned = false;
        guided = false;
        phase = Phase::Observing;
        ripple = Ripple();
    }
    void hide() {
        visible = false;
        fading = false;
        end_session();
    }
    Display resolve(bool has_rect, const Rect& rect, Host& host, Vec2 around) {
        if (has_rect && is_screen(rect)) return host.display_at(rect.area().center());
        return host.display_at(around);
    }
    void appear(const Display& on, Vec2 goal, double now) {
        if (annotations_only) visible = annotations_only = false;
        Vec2 start = goal;
        if (!visible) {
            if (now - heard > kVoiceHold) silence();
            since = now;
        } else if (display == on) {
            start = tip(now);
        }
        display = on;
        from = start;
        to = goal;
        glide_began = now;
        visible = true;
        fading = false;
    }
    void greet(double now) {
        ripple = {to + kStarCenter * display.unit, kPeriwinkle, now, kGreetingTime, 1.2, 3.0};
    }
    void show(const Command& c, Host& host, double now) {
        if (guided) {
            guided = false;
            silence();
        }
        phase = c.phase;
        const bool showing = visible && !annotations_only;
        Vec2 goal = c.has_cursor ? c.cursor : c.has_target ? c.target.area().center() : showing ? tip(now) : host.pointer();
        const Display on = resolve(true, c.display, host, goal);
        if (!c.has_cursor && !c.has_target && !(showing && display == on)) goal = held_tip(on, goal);
        appear(on, goal, now);
        if (c.click_ripple) {
            const std::uint32_t color = c.phase == Phase::Confirming || c.phase == Phase::Error ? kCoral
                                        : c.phase == Phase::Done ? kSage : kPeriwinkle;
            ripple = {goal, color, now, kRippleTime, 0.28, 2.1};
        }
    }
    void summon(const Command& c, Host& host, double now) {
        const Display on = resolve(c.has_display, c.display, host, c.has_at ? c.at : host.pointer());
        const bool in_place = !c.has_at && visible && !annotations_only && !guided && display == on;
        summoned = true;
        phase = Phase::Observing;
        if (guided) {
            guided = false;
            if (voice == Voice::Guiding || now - heard > kVoiceHold) silence();
        }
        if (!in_place) {
            const Vec2 beside = host.pointer() + Vec2{26, 22} * on.unit;
            appear(on, held_tip(on, c.has_at ? c.at : beside), now);
        }
        greet(now);
    }
    void start_guide(const Command& c, Host& host, double now) {
        const Display on = resolve(true, c.display, host, c.step.rect.area().center());
        guide = lay_out(on, c.step, [&host](const std::string& t, Font f) { return host.text_width(t, f); });
        ++guide_generation;
        summoned = true;
        phase = Phase::Observing;
        appear(on, guide.tip, now);
        guided = true;
    }
};

using Overlay = Stage;

inline bool same_origin(const std::string& url, const std::string& origin) {
    if (url.compare(0, origin.size(), origin) != 0) return false;
    if (url.size() == origin.size()) return true;
    const char next = url[origin.size()];
    return next == '/' || next == '?' || next == '#';
}

inline std::string origin_of(const std::string& url) {
    const std::size_t scheme = url.find("://");
    if (scheme == std::string::npos) return std::string();
    std::string origin = url.substr(0, url.find_first_of("/?#", scheme + 3));
    if (origin.compare(0, 7, "http://") == 0 && origin.size() > 10 && origin.compare(origin.size() - 3, 3, ":80") == 0)
        origin.resize(origin.size() - 3);
    return origin;
}

inline bool is_loopback_url(const std::string& url) {
    for (const char c : url)
        if (static_cast<unsigned char>(c) <= 0x20 || static_cast<unsigned char>(c) >= 0x7F ||
            std::strchr("\"'<>\\`", c))
            return false;
    for (const char* host : {"http://127.0.0.1", "http://localhost", "http://[::1]"}) {
        std::size_t at = std::strlen(host);
        if (url.compare(0, at, host) != 0) continue;
        if (at < url.size() && url[at] == ':') {
            const std::size_t first = ++at;
            long port = 0;
            while (at < url.size() && at - first < 5 && url[at] >= '0' && url[at] <= '9') port = port * 10 + (url[at++] - '0');
            if (at == first || url[first] == '0' || port > 65535) return false;
        }
        return at == url.size() || url[at] == '/' || url[at] == '?' || url[at] == '#';
    }
    return false;
}

inline int absolute_coordinate(int pixel, int origin, int extent) {
    if (extent <= 0) return 0;
    const long long offset = std::min<long long>(std::max<long long>(static_cast<long long>(pixel) - origin, 0), extent - 1);
    return static_cast<int>((offset * 65536 + extent - 1) / extent);
}

struct Chord {
    std::vector<std::uint16_t> modifiers;
    std::uint16_t key = 0;
};

inline bool parse_chord(const std::string& source, Chord& out) {
    static const std::pair<const char*, std::uint16_t> modifiers[] = {{"ctrl", 0x11}, {"shift", 0x10}, {"alt", 0x12}, {"win", 0x5B}};
    static const std::pair<const char*, std::uint16_t> keys[] = {
        {"enter", 0x0D}, {"tab", 0x09}, {"escape", 0x1B}, {"backspace", 0x08}, {"delete", 0x2E}, {"space", 0x20},
        {"left", 0x25}, {"up", 0x26}, {"right", 0x27}, {"down", 0x28}, {"home", 0x24}, {"end", 0x23},
        {"pageup", 0x21}, {"pagedown", 0x22}};
    out = Chord();
    std::size_t at = 0;
    for (;;) {
        const std::size_t plus = source.find('+', at);
        std::string part = source.substr(at, plus == std::string::npos ? std::string::npos : plus - at);
        for (char& c : part)
            if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
        if (plus != std::string::npos) {
            std::uint16_t code = 0;
            for (const auto& m : modifiers)
                if (part == m.first) code = m.second;
            if (!code) return false;
            out.modifiers.push_back(code);
            at = plus + 1;
            continue;
        }
        for (const auto& k : keys)
            if (part == k.first) out.key = k.second;
        if (part.size() == 1 && ((part[0] >= 'a' && part[0] <= 'z') || (part[0] >= '0' && part[0] <= '9')))
            out.key = static_cast<std::uint16_t>(part[0] >= 'a' ? part[0] - 'a' + 'A' : part[0]);
        return out.key != 0;
    }
}

inline std::string quote_json(const std::string& s) {
    static const char* const hex = "0123456789abcdef";
    std::string out = "\"";
    for (const char c : s) {
        const auto b = static_cast<unsigned char>(c);
        if (c == '"' || c == '\\') {
            out += '\\';
            out += c;
        } else if (b < 0x20 || c == '<') {
            out += "\\u00";
            out += hex[b >> 4];
            out += hex[b & 15];
        } else {
            out += c;
        }
    }
    return out + '"';
}

inline bool is_valid_constellation_path(const std::string& path) {
    if (path.compare(0, 5, "/api/") != 0 || path.find("..") != std::string::npos) return false;
    for (const char c : path) {
        const auto b = static_cast<unsigned char>(c);
        if (b <= 0x20 || b >= 0x7F || c == '#' || c == '\\') return false;
    }
    return true;
}

inline bool normalize_http_method(const std::string& raw, std::string& out) {
    std::string upper = raw.empty() ? std::string("GET") : raw;
    for (char& c : upper)
        if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 'a' + 'A');
    for (const char* known : {"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"}) {
        if (upper != known) continue;
        out = upper;
        return true;
    }
    return false;
}

inline std::uint16_t parse_port_or_default(const std::string& raw, std::uint16_t fallback = 4207) {
    if (raw.empty() || raw.size() > 5 || raw[0] == '0') return fallback;
    std::uint32_t port = 0;
    for (const char c : raw) {
        if (c < '0' || c > '9') return fallback;
        port = port * 10 + static_cast<std::uint32_t>(c - '0');
    }
    return port <= 65535 ? static_cast<std::uint16_t>(port) : fallback;
}

inline std::string percent_encode_component(const std::string& raw) {
    static const char* const hex = "0123456789ABCDEF";
    std::string out;
    for (const char c : raw) {
        const auto b = static_cast<unsigned char>(c);
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')) {
            out += c;
        } else {
            out += '%';
            out += hex[b >> 4];
            out += hex[b & 15];
        }
    }
    return out;
}

inline bool parse_loopback_host_port(const std::string& origin, std::string& host, std::uint16_t& port) {
    if (!is_loopback_url(origin) || origin.find_first_of("/?#", 7) != std::string::npos) return false;
    const std::string authority = origin.substr(7);
    const bool bracketed = authority[0] == '[';
    const std::size_t end = bracketed ? authority.find(']') : authority.find(':');
    const std::size_t colon = authority.find(':', bracketed ? end : 0);
    host = bracketed ? authority.substr(1, end - 1) : authority.substr(0, end);
    port = colon == std::string::npos ? std::uint16_t{80} : parse_port_or_default(authority.substr(colon + 1), 80);
    return true;
}

inline std::string bridge_reply_script(long long id, bool ok, int status, const std::string& text) {
    return "window.__starfallBridgeReply && window.__starfallBridgeReply(" + std::to_string(id) + "," + (ok ? "true" : "false") + "," +
           std::to_string(status) + "," + quote_json(text) + ")";
}

inline std::string visible_script(bool visible) {
    return std::string("window.__starfallVisible && window.__starfallVisible(") + (visible ? "true" : "false") + ")";
}

inline bool is_utf8(const std::string& s) {
    for (std::size_t i = 0; i < s.size();) {
        const std::size_t n = utf8_length(s, i);
        if (!n) return false;
        i += n;
    }
    return true;
}

struct PickedTarget {
    std::string app_name;
    std::uint64_t window_id = 0;
    std::string window_title, title, role;
    std::int32_t x = 0, y = 0;
    std::uint32_t w = 0, h = 0;
    std::int64_t observed_at_ms = 0;
};

inline bool parse_cursor_target(const std::string& body, PickedTarget& out) {
    Json root;
    if (!JsonParser::parse(body, root)) return false;
    const Json* context = root.get("context");
    const Json& found = context && context->type == Json::Object ? *context : root;
    const Json* secure = found.get("secure");
    if (secure && secure->type != Json::Null && (secure->type != Json::Bool || secure->boolean)) return false;
    const Json* bounds = found.get("bounds");
    Rect rect;
    if (!bounds || !read::rect(*bounds, rect) || !rect.w || !rect.h) return false;
    PickedTarget target;
    read::text(found.get("app_name"), target.app_name);
    read::text(found.get("window_title"), target.window_title);
    read::text(found.get("title"), target.title);
    read::text(found.get("role"), target.role);
    double window = 0;
    if (read::integer(found.get("window_id"), 0, 9007199254740991.0, window)) target.window_id = static_cast<std::uint64_t>(window);
    target.x = rect.x;
    target.y = rect.y;
    target.w = rect.w;
    target.h = rect.h;
    out = std::move(target);
    return true;
}

inline std::string picked_targets_json(const std::vector<PickedTarget>& targets) {
    std::string out = "[";
    for (const PickedTarget& t : targets) {
        if (out.size() > 1) out += ',';
        out += "{\"kind\":\"element\",\"app_name\":" + quote_json(t.app_name) + ",\"window_id\":" + std::to_string(t.window_id) +
               ",\"window_title\":" + quote_json(t.window_title) + ",\"title\":" + quote_json(t.title) + ",\"role\":" + quote_json(t.role) +
               ",\"bounds\":{\"x\":" + std::to_string(t.x) + ",\"y\":" + std::to_string(t.y) + ",\"w\":" + std::to_string(t.w) +
               ",\"h\":" + std::to_string(t.h) + "},\"observed_at_ms\":" + std::to_string(t.observed_at_ms) + "}";
    }
    return out + "]";
}

inline bool matches_picked_target(const std::vector<PickedTarget>& targets, const Rect& r) {
    return std::any_of(targets.begin(), targets.end(),
                       [&](const PickedTarget& t) { return t.x == r.x && t.y == r.y && t.w == r.w && t.h == r.h; });
}

}
