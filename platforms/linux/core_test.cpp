#include "core.h"
#include "os_bridge_linux.h"

#include <cstdio>
#include <map>
#include <sstream>

static int failures = 0;

#define CHECK(condition)                                                  \
    do {                                                                  \
        if (!(condition)) {                                               \
            std::fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #condition); \
            ++failures;                                                   \
        }                                                                 \
    } while (0)

using sfl::OverlayCommand;

static sfl::Env env_of(std::map<std::string, std::string> vars) {
    return [vars](const char* name) {
        const auto it = vars.find(name);
        return it == vars.end() ? std::string() : it->second;
    };
}

static bool parses(const std::string& line) {
    OverlayCommand cmd;
    return sfl::parse_command(line, cmd);
}

static void test_commands() {
    OverlayCommand cmd;
    CHECK(sfl::parse_command(
        R"({"type":"show","display":{"x":-1920,"y":0,"w":1920,"h":1080},"cursor":{"x":5,"y":6},"click_ripple":true,"phase":"skill_replay","label":"Save \u00e9\ud83c\udf1f","elapsed_ms":1200})",
        cmd));
    CHECK(cmd.kind == OverlayCommand::Show && cmd.display.value.x == -1920 && cmd.display.value.w == 1920);
    CHECK(cmd.cursor.present && cmd.cursor.value.y == 6 && !cmd.target.present && !cmd.gaze.present);
    CHECK(cmd.click_ripple && cmd.phase == "skill_replay" && cmd.elapsed_ms == 1200);
    CHECK(cmd.label == "Save \xC3\xA9\xF0\x9F\x8C\x9F");

    CHECK(sfl::parse_command(R"({"type":"show","display":{"x":0,"y":0,"w":1,"h":1},"future":[1.5e3,null]})", cmd));
    CHECK(cmd.phase == "observing" && !cmd.click_ripple && !cmd.cursor.present);

    CHECK(sfl::parse_command(R"({"type":"summon","at":{"x":400,"y":300}})", cmd));
    CHECK(cmd.kind == OverlayCommand::Summon && cmd.at.present && cmd.at.value.x == 400 && !cmd.display.present);
    CHECK(sfl::parse_command(R"({"type":"summon"})", cmd) && !cmd.at.present);

    CHECK(sfl::parse_command(R"({"type":"voice_state","state":"listening","audio_level":200})", cmd));
    CHECK(cmd.kind == OverlayCommand::VoiceState && cmd.voice_state == "listening" && cmd.audio_level.value == 200);

    CHECK(sfl::parse_command(
        R"({"type":"guide","display":{"x":0,"y":0,"w":1920,"h":1080},"step":{"index":0,"total":3,"target_ref":"@m1","rect":{"x":100,"y":200,"w":80,"h":32},"title":"Click Save","hint":"Press","advance_on":"manual_next"}})",
        cmd));
    CHECK(cmd.kind == OverlayCommand::Guide && cmd.step.total == 3 && cmd.step.rect.h == 32);
    CHECK(cmd.step.target_ref == "@m1" && cmd.step.title == "Click Save" && cmd.step.advance_on == "manual_next");

    CHECK(sfl::parse_command(R"({"type":"dismiss"})", cmd) && cmd.kind == OverlayCommand::Dismiss);
    CHECK(sfl::parse_command(R"({"type":"hide"})", cmd) && cmd.kind == OverlayCommand::Hide);
    CHECK(sfl::parse_command(" {\"type\":\"quit\"}\r", cmd) && cmd.kind == OverlayCommand::Quit);

    for (const char* bad : {
             "", "quit", "[]", R"({"type":"reboot"})", R"({"kind":"quit"})", R"({"type":"quit"}x)",
             R"({"type":"quit",})", R"({"type":"hide","type":"quit"})", R"({"type":"show"})", R"({"type":"guide"})",
             R"({"type":"show","display":{"x":0,"y":0,"w":-1,"h":1}})",
             R"({"type":"show","display":{"x":0.5,"y":0,"w":1,"h":1}})",
             R"({"type":"show","display":{"x":0,"y":0,"w":1,"h":1},"phase":"dancing"})",
             R"({"type":"voice_state","state":"shouting"})", R"({"type":"voice_state","state":"idle","audio_level":256})",
             R"({"type":"summon","at":{"x":1}})", R"({"type":"quit","a":"\ud800"})", "{\"type\":\"qu\nit\"}"})
        CHECK(!parses(bad));
    CHECK(!parses(R"({"type":"quit","a":)" + std::string(100, '[') + std::string(100, ']') + "}"));
    CHECK(!parses(R"({"type":"quit"})" + std::string(sfl::kMaxLine, ' ')));
}

static void test_line_buffer() {
    sfl::LineBuffer buffer;
    CHECK(buffer.feed("{\"type\":", 8).empty());
    const auto lines = buffer.feed("\"hide\"}\nx\npartial", 17);
    CHECK(lines.size() == 2 && lines[0] == "{\"type\":\"hide\"}" && lines[1] == "x");

    sfl::LineBuffer flood;
    const std::string huge(sfl::kMaxLine + 5, 'a');
    CHECK(flood.feed(huge.data(), huge.size()).empty());
    const auto after = flood.feed("\nok\n", 4);
    CHECK(after.size() == 1 && after[0] == "ok");
}

static void test_sessions() {
    using sfl::Session;
    CHECK(sfl::detect_session(env_of({})) == Session::Headless);
    CHECK(sfl::detect_session(env_of({{"XDG_SESSION_TYPE", "wayland"}})) == Session::Headless);
    CHECK(sfl::detect_session(env_of({{"DISPLAY", ":0"}})) == Session::X11);
    CHECK(sfl::detect_session(env_of({{"DISPLAY", ":0"}, {"XDG_SESSION_TYPE", "x11"}})) == Session::X11);
    CHECK(sfl::detect_session(env_of({{"DISPLAY", ":0"}, {"XDG_SESSION_TYPE", "wayland"}})) == Session::Wayland);
    CHECK(sfl::detect_session(env_of({{"DISPLAY", ":0"}, {"WAYLAND_DISPLAY", "wayland-0"}})) == Session::Wayland);
    CHECK(sfl::detect_session(env_of({{"DISPLAY", ""}, {"WAYLAND_DISPLAY", ""}})) == Session::Headless);

    CHECK(!sfl::atspi_expected(env_of({})));
    CHECK(sfl::atspi_expected(env_of({{"DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"}})));
    CHECK(!sfl::atspi_expected(env_of({{"XDG_RUNTIME_DIR", "/run/user/1000"}, {"NO_AT_BRIDGE", "1"}})));
    CHECK(sfl::parse_atspi_address("('unix:path=/run/user/1000/at-spi/bus,guid=ab',)\n") ==
          "unix:path=/run/user/1000/at-spi/bus,guid=ab");
    CHECK(sfl::parse_atspi_address("Error: no such name").empty() && sfl::parse_atspi_address("('").empty());
}

static void test_urls() {
    for (const char* good : {"http://127.0.0.1:4317/", "http://localhost:4317", "https://[::1]:8443/a?b#c",
                             "HTTP://LOCALHOST/", "http://127.255.0.9/"})
        CHECK(sfl::is_loopback_url(good));
    for (const char* bad : {"", "127.0.0.1:4317", "file:///etc/passwd", "http://example.com/", "http://127.0.0.1.evil.example/",
                            "http://127.0.0.1@evil.example/", "http://evil.example#@127.0.0.1/", "http://localhost.evil.example/",
                            "http://0.0.0.0/", "http://127.0.0.256/", "http://127.0.0.01/", "http://127.1/",
                            "http://[::1]evil/", "http://127.0.0.1:0/", "http://127.0.0.1:70000/", "http://127.0.0.1:/",
                            "http://127.0.0.1\\@evil.example/", "http://127.0.0.1/ a"})
        CHECK(!sfl::is_loopback_url(bad));

    const std::string home = sfl::kDefaultUrl;
    CHECK(sfl::same_origin("http://127.0.0.1:4317/v1?x=1", home));
    CHECK(!sfl::same_origin("http://127.0.0.1:43170/", home) && !sfl::same_origin("https://127.0.0.1:4317/", home));
    CHECK(!sfl::same_origin("http://localhost:4317/", home));

    CHECK(sfl::openable_url("https://example.com/a?b=1&c=2") && sfl::openable_url("mailto:a@b.co"));
    for (const char* bad : {"file:///etc/passwd", "javascript:alert(1)", "/usr/bin/x", "-h", "mailto:", "https://",
                            "https://a b", "https://a\nb"})
        CHECK(!sfl::openable_url(bad));

    CHECK(sfl::load_config(env_of({})).url == sfl::kDefaultUrl);
    CHECK(sfl::load_config(env_of({{"STARFALL_HUD_URL", "http://127.0.0.1:5000/"}})).url == "http://127.0.0.1:5000/");
    CHECK(sfl::load_config(env_of({{"STARFALL_HUD_URL", "http://example.com/"}})).url == sfl::kDefaultUrl);
    CHECK(sfl::overlay_disabled(env_of({{"STARFALL_NO_OVERLAY", "1"}})) && !sfl::overlay_disabled(env_of({})));
}

static std::vector<std::string> opened;

static sfl::os::Host fake_host(std::map<std::string, std::string> vars, std::map<std::string, std::string> replies) {
    sfl::os::Host host;
    host.env = env_of(vars);
    host.run = [replies](const std::vector<std::string>& args) {
        std::string key;
        for (const auto& arg : args) key += key.empty() ? arg : " " + arg;
        const auto it = replies.find(key);
        sfl::os::Output out;
        out.ok = it != replies.end();
        if (out.ok) out.text = it->second;
        return out;
    };
    host.open = [](const std::string& url) {
        opened.push_back(url);
        return true;
    };
    host.process_name = [](long pid) { return pid == 42 ? std::string("editor") : std::string(); };
    host.now_ms = [] { return std::int64_t{1234}; };
    return host;
}

static bool json_of(const std::string& line, sfl::Json& out) {
    out = sfl::Json();
    return sfl::JsonReader(line).document(out);
}

static std::string field(const sfl::Json& json, const char* key) {
    const sfl::Json* found = json.get(key);
    return found ? found->text : std::string("<missing>");
}

static void test_os_bridge() {
    const sfl::os::Host x11 = fake_host(
        {{"DISPLAY", ":0"}},
        {{"xdotool getdisplaygeometry", "1920 1080\n"},
         {"xdotool getactivewindow", "77\n"},
         {"xdotool getwindowgeometry --shell 77", "WINDOW=77\nX=10\nY=20\nWIDTH=300\nHEIGHT=200\nSCREEN=0\n"},
         {"xdotool getwindowname 77", "a \"b\" \xff\t\n"},
         {"xdotool getwindowpid 77", "42\n"},
         {"xdotool getmouselocation --shell", "X=5\nY=-6\nSCREEN=0\nWINDOW=1\n"},
         {"pactl list short sources", "0\tsink.monitor\tmodule\n1\tusb-mic\tmodule\n"}});
    const sfl::os::Host wayland = fake_host({{"WAYLAND_DISPLAY", "wayland-0"}, {"DISPLAY", ":0"}}, {});
    sfl::Json json;

    CHECK(json_of(sfl::os::handle(R"({"op":"observe","args":{}})", x11).json, json));
    CHECK(field(json, "app_name") == "editor" && field(json, "app_pid") == "42" && field(json, "timestamp_ms") == "1234");
    CHECK(field(json, "window_title") == "a \"b\" \xef\xbf\xbd\t" && field(json, "content_hash").size() == 16);
    CHECK(json.get("nodes") && json.get("nodes")->items.size() == 1);
    CHECK(sfl::os::handle(R"({"op":"cursor_pos"})", x11).json == R"({"x":5,"y":-6})");
    CHECK(json_of(sfl::os::handle(R"({"op":"element_at","args":{"x":10,"y":20}})", x11).json, json));
    CHECK(field(json, "role") == "window" && field(json, "app_name") == "editor" && field(json, "value").empty());
    CHECK(field(json, "window_title") == field(json, "title") && json.get("bounds") && json.get("secure"));
    for (const char* omitted : {R"({"op":"element_at"})", R"({"op":"element_at","args":{"x":null,"y":null}})"}) {
        CHECK(json_of(sfl::os::handle(omitted, x11).json, json));
        CHECK(field(json, "error") == "target_not_found");
    }
    for (const char* outside : {R"({"op":"element_at","args":{"x":310,"y":20}})",
                                R"({"op":"element_at","args":{"x":10,"y":19}})"}) {
        CHECK(json_of(sfl::os::handle(outside, x11).json, json));
        CHECK(field(json, "error") == "target_not_found");
    }
    for (const char* op : {R"({"op":"observe"})", R"({"op":"cursor_pos"})", R"({"op":"element_at","args":{"x":1,"y":1}})"}) {
        CHECK(json_of(sfl::os::handle(op, wayland).json, json));
        CHECK(field(json, "error") == "unsupported");
    }

    CHECK(json_of(sfl::os::handle(R"({"op":"permissions"})", x11).json, json));
    CHECK(json.get("accessibility") && json.get("accessibility")->flag && !json.get("screen_recording")->flag);
    CHECK(json_of(sfl::os::handle(R"({"op":"permissions"})", wayland).json, json));
    CHECK(json.get("accessibility") && !json.get("accessibility")->flag);
    CHECK(json_of(sfl::os::handle(R"({"op":"audio_caps"})", x11).json, json));
    CHECK(json.get("mic_available")->flag && json.get("loopback_available")->flag);
    CHECK(json_of(sfl::os::handle(R"({"op":"audio_caps"})", wayland).json, json));
    CHECK(!json.get("mic_available")->flag && !json.get("loopback_available")->flag);

    opened.clear();
    for (const char* good : {"http://127.0.0.1:4317/", "HTTPS://example.com/a?b=1&c=2"})
        CHECK(sfl::os::handle(std::string(R"({"op":"open_url","args":{"url":")") + good + "\"}}", x11).ok);
    CHECK(opened.size() == 2);
    for (const char* bad : {"", "file:///etc/passwd", "javascript:alert(1)", "mailto:a@b.co", "ftp://a", "-h", "https://",
                            "https:///x", "https://:80", "https://u@host/", "https://a b", "https://a\\nb",
                            "https://a\\u0000b", "https://<a>", " https://a", "https:example.com"}) {
        const sfl::os::Reply reply =
            sfl::os::handle(std::string(R"({"op":"open_url","args":{"url":")") + bad + "\"}}", x11);
        CHECK(!reply.ok && json_of(reply.json, json) && field(json, "rung") == "browser");
    }
    CHECK(opened.size() == 2);

    for (const char* invalid : {"", "[]", "{}", R"({"op":1})", R"({"op":"observe","args":[1]})",
                                R"({"op":"element_at","args":{"x":1}})", R"({"op":"element_at","args":{"x":"1","y":1}})",
                                R"({"op":"element_at","args":{"x":1e99,"y":1}})"}) {
        CHECK(json_of(sfl::os::handle(invalid, x11).json, json));
        CHECK(field(json, "error") == "invalid_request");
    }
    CHECK(json_of(sfl::os::handle(R"({"op":"click","args":{}})", x11).json, json));
    CHECK(field(json, "error") == "unknown_op");

    std::istringstream in("\n{\"op\":\"cursor_pos\"}\r\n" + std::string(sfl::os::kMaxRequest + 10, 'x') +
                          "\n{\"op\":\"cursor_pos\"}\n{\"op\":\"quit\"}\n{\"op\":\"cursor_pos\"}\n");
    std::ostringstream out;
    sfl::os::serve(in, out, x11);
    std::istringstream replies(out.str());
    std::vector<std::string> lines;
    for (std::string line; std::getline(replies, line);) lines.push_back(line);
    CHECK(lines.size() == 4 && lines[0] == lines[2] && lines[1].find("invalid_request") != std::string::npos);
    CHECK(lines.size() == 4 && lines[3] == R"({"ok":true})");
}

int main() {
    test_commands();
    test_line_buffer();
    test_sessions();
    test_urls();
    test_os_bridge();
    if (failures) return 1;
    std::puts("core_test: ok");
    return 0;
}
