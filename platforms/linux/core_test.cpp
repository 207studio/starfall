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
    const sfl::Env hud = env_of({{"STARFALL_HUD_URL", "http://127.0.0.1:5000/"}});
    CHECK(sfl::load_config(hud, {"--url", "http://localhost:6000/"}).url == "http://localhost:6000/");
    CHECK(sfl::load_config(hud, {"--url", "http://example.com/"}).url == "http://127.0.0.1:5000/");
    CHECK(sfl::load_config(hud, {"--url"}).url == "http://127.0.0.1:5000/");
    CHECK(sfl::load_config(env_of({}), {"--verbose", "--url", "http://[::1]:7000/"}).url == "http://[::1]:7000/");
    CHECK(sfl::overlay_disabled(env_of({{"STARFALL_NO_OVERLAY", "1"}})) && !sfl::overlay_disabled(env_of({})));
}

static void test_scripts() {
    CHECK(sfl::js_string("a\\b'c\nd\re\xE2\x80\xA8" "f\xE2\x80\xA9" "g\xE2\x80\xA6") ==
          "'a\\\\b\\'c\\nd\\re\\u2028f\\u2029g\xE2\x80\xA6'");
    CHECK(sfl::event_script(R"({"type":"hide","label":"'});alert(1);//\n"})") ==
          R"(window.dispatchEvent(new CustomEvent('starfall:overlay',{detail:JSON.parse('{"type":"hide","label":"\'});alert(1);//\\n"}')}));)");
    const std::string secret = sfl::secret_script("a'b\\", sfl::kDefaultUrl);
    CHECK(secret.find("{value:'a\\'b\\\\'}") != std::string::npos);
    CHECK(secret.find("location.origin===new URL('http://127.0.0.1:4317/').origin") != std::string::npos);
    CHECK(std::string(sfl::visibility_script(true)) == "window.__starfallVisible && window.__starfallVisible(true);");
    CHECK(std::string(sfl::visibility_script(false)) == "window.__starfallVisible && window.__starfallVisible(false);");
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
    host.run_stdin = [](const std::vector<std::string>&, const std::string&) { return false; };
    host.launch = [](const std::vector<std::string>&, int) { return false; };
    host.has_tool = [](const std::string&) { return false; };
    host.grab = [](const std::string&) { return sfl::os::Output(); };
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
    CHECK(json.get("window_id") && json.get("window_id")->type == sfl::Json::Number && field(json, "window_id") == "77");
    CHECK(field(json, "window_title") == "a \"b\" \xef\xbf\xbd\t" && field(json, "content_hash").size() == 16);
    CHECK(json.get("nodes") && json.get("nodes")->items.size() == 1);
    CHECK(sfl::os::handle(R"({"op":"cursor_pos"})", x11).json == R"({"x":5,"y":-6})");
    CHECK(json_of(sfl::os::handle(R"({"op":"element_at","args":{"x":10,"y":20}})", x11).json, json));
    CHECK(field(json, "role") == "window" && field(json, "app_name") == "editor" && field(json, "value").empty());
    CHECK(json.get("window_id") && json.get("window_id")->type == sfl::Json::Number && field(json, "window_id") == "77");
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
    CHECK(json_of(sfl::os::handle(R"({"op":"teleport","args":{}})", x11).json, json));
    CHECK(field(json, "error") == "unknown_op");

    CHECK(sfl::os::handle(R"({"op":"stop_stream","args":{}})", x11).json == R"({"ok":true})");
    const sfl::os::Host chained = fake_host(
        {{"DISPLAY", ":0"}},
        {{"xdotool getdisplaygeometry", "1920 1080\n"},
         {"xdotool getactivewindow getwindowgeometry --shell getwindowpid getwindowname",
          "77\nWINDOW=77\nX=10\nY=20\nWIDTH=300\nHEIGHT=200\nSCREEN=0\n42\nChained Title\n"}});
    CHECK(json_of(sfl::os::handle(R"({"op":"observe","args":{}})", chained).json, json));
    CHECK(field(json, "app_name") == "editor" && field(json, "window_id") == "77" && field(json, "window_title") == "Chained Title");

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

static std::string joined(const std::vector<std::string>& args) {
    std::string out;
    for (const auto& arg : args) out += (out.empty() ? "" : " ") + arg;
    return out;
}

struct Desktop {
    std::vector<std::string> calls;
    std::vector<std::string> tools;
    std::string piped, image;
    bool works = true;
    sfl::os::Host host = fake_host({{"DISPLAY", ":0"}}, {});

    Desktop() {
        host.run = [this](const std::vector<std::string>& args) {
            sfl::os::Output out;
            out.ok = true;
            if (joined(args) == "xdotool getdisplaygeometry") {
                out.text = "1920 1080\n";
                return out;
            }
            calls.push_back(joined(args));
            out.ok = works;
            return out;
        };
        host.run_stdin = [this](const std::vector<std::string>& args, const std::string& input) {
            calls.push_back(joined(args));
            piped = input;
            return works;
        };
        host.launch = [this](const std::vector<std::string>& args, int) {
            calls.push_back(joined(args));
            return works;
        };
        host.has_tool = [this](const std::string& name) {
            for (const auto& tool : tools)
                if (tool == name) return true;
            return false;
        };
        host.grab = [this](const std::string& tool) {
            calls.push_back(tool);
            return sfl::os::Output{!image.empty(), image};
        };
    }
    Desktop(const Desktop&) = delete;
    Desktop& operator=(const Desktop&) = delete;

    sfl::Json ask(const std::string& op, const std::string& args) {
        calls.clear();
        sfl::Json json;
        CHECK(json_of(sfl::os::handle("{\"op\":\"" + op + "\",\"args\":" + args + "}", host).json, json));
        return json;
    }

    bool sends(const std::string& op, const std::string& args, const std::vector<std::string>& expected) {
        const sfl::Json json = ask(op, args);
        const bool ok = json.get("ok") && json.get("ok")->flag && calls == expected;
        if (!ok)
            for (const auto& call : calls) std::fprintf(stderr, "%s sent: %s\n", op.c_str(), call.c_str());
        return ok;
    }

    bool rejects(const std::string& op, const std::string& args) {
        const sfl::Json json = ask(op, args);
        return json.get("ok") && !json.get("ok")->flag && json.get("rung") && calls.empty();
    }
};

static void test_input() {
    Desktop d;
    CHECK(d.sends("click", R"({"x":5,"y":6})", {"xdotool mousemove 5 6 click --repeat 1 --delay 60 1"}));
    CHECK(d.sends("click", R"({"point":{"x":5,"y":6},"button":"right","clicks":2,"modifiers":["cmd","shift","ctrl"]})",
                  {"xdotool keydown ctrl+shift mousemove 5 6 click --repeat 2 --delay 60 3 keyup ctrl+shift"}));
    for (const char* bad : {"{}", R"({"x":1})", R"({"x":1,"y":1,"button":"side"})", R"({"x":1,"y":1,"clicks":4})",
                            R"({"x":1,"y":1,"clicks":0})", R"({"x":1,"y":1,"modifiers":["a"]})",
                            R"({"x":1,"y":1,"modifiers":"ctrl"})", R"({"point":[1,2]})", R"({"x":-1,"y":1})",
                            R"({"x":1920,"y":1})"})
        CHECK(d.rejects("click", bad));

    CHECK(d.sends("move_cursor", R"({"x":7,"y":8})", {"xdotool mousemove 7 8"}));
    CHECK(d.rejects("move_cursor", "{}"));

    CHECK(d.sends("drag", R"({"from_x":0,"from_y":10,"to_x":50,"to_y":0,"button":"middle","modifiers":["alt"]})",
                  {"xdotool keydown alt mousemove 0 10 mousedown 2 sleep 0.03 mousemove 10 8 sleep 0.03 mousemove 20 6 "
                   "sleep 0.03 mousemove 30 4 sleep 0.03 mousemove 40 2 sleep 0.03 mousemove 50 0 sleep 0.03 mouseup 2 "
                   "keyup alt"}));
    CHECK(d.rejects("drag", R"({"from_x":0,"from_y":10,"to_x":50})"));
    CHECK(d.rejects("drag", R"({"from_x":0,"from_y":10,"to_x":50,"to_y":5000})"));

    CHECK(d.sends("scroll", R"({"dy":-250,"x":1,"y":2,"modifiers":["ctrl"]})",
                  {"xdotool mousemove 1 2", "xdotool keydown ctrl click --repeat 3 --delay 1 5 keyup ctrl"}));
    CHECK(d.sends("scroll", R"({"dx":-100,"dy":5100})",
                  {"xdotool click --repeat 50 --delay 1 4", "xdotool click --repeat 1 --delay 1 4",
                   "xdotool click --repeat 1 --delay 1 7"}));
    CHECK(d.sends("scroll", "{}", {}));
    CHECK(d.rejects("scroll", R"({"dy":100001})") && d.rejects("scroll", R"({"dy":1,"x":1})"));

    CHECK(d.sends("type_text", R"({"text":"-h \uacf5","submit":true})",
                  {"xdotool type --delay 12 -- -h \xEA\xB3\xB5", "xdotool key Return"}));
    CHECK(d.sends("type_text", "{\"text\":\"" + std::string(63, 'a') + "\xEA\xB3\xB5z\"}",
                  {"xdotool type --delay 12 -- " + std::string(63, 'a') + "\xEA\xB3\xB5", "xdotool type --delay 12 -- z"}));
    CHECK(d.ask("type_text", "{\"text\":\"" + std::string(20000, 'a') + "\"}").get("ok")->flag && d.calls.size() == 40);
    CHECK(d.rejects("type_text", "{\"text\":\"" + std::string(20001, 'a') + "\"}"));
    CHECK(d.rejects("type_text", "{}") && d.rejects("type_text", R"({"text":"a\u0000b"})"));
    CHECK(d.rejects("type_text", R"({"text":"a","submit":1})") && d.rejects("type_text", "{\"text\":\"\xff\"}"));

    CHECK(field(d.ask("paste", R"({"text":"hi"})"), "error") == "unsupported" && d.calls.empty());
    d.tools = {"xclip"};
    CHECK(d.sends("paste", R"({"text":"hi\n"})", {"xclip -selection clipboard", "xdotool key ctrl+v"}) && d.piped == "hi\n");

    const std::pair<const char*, const char*> combos[] = {
        {R"(["cmd","c"])", "ctrl+c"}, {R"(["T","shift","META"])", "shift+ctrl+t"}, {R"(["browser_back"])", "alt+Left"},
        {R"(["browser_forward"])", "alt+Right"}, {R"(["del"])", "Delete"}, {R"(["enter"])", "Return"},
        {R"(["esc"])", "Escape"}, {R"(["alt","F4"])", "alt+F4"}, {R"(["f12"])", "F12"}, {R"(["up"])", "Up"},
        {R"(["XF86AudioRaiseVolume"])", "XF86AudioRaiseVolume"}, {R"(["ctrl","+"])", "ctrl+plus"}};
    for (const auto& combo : combos)
        CHECK(d.sends("key_combo", std::string("{\"keys\":") + combo.first + "}", {std::string("xdotool key ") + combo.second}));
    for (const char* bad : {"{}", R"({"keys":[]})", R"({"keys":["nope"]})", R"({"keys":["f13"]})", R"({"keys":["--help"]})",
                            R"({"keys":[1]})", R"({"keys":["a","a","a","a","a","a","a","a","a","a","a","a","a","a","a","a","a"]})"})
        CHECK(d.rejects("key_combo", bad));

    CHECK(d.sends("key_hold", R"({"key":"cmd","down":true})", {"xdotool keydown ctrl"}));
    CHECK(d.sends("key_hold", R"({"key":"left","down":false})", {"xdotool keyup Left"}));
    CHECK(d.rejects("key_hold", R"({"key":"a"})") && d.rejects("key_hold", R"({"key":"nope","down":true})"));

    CHECK(d.sends("reset_input", "{}", {}));
    CHECK(sfl::os::handle(R"({"op":"reset_input"})", d.host).json ==
          R"({"ok":true,"rung":"hid_coordinate","detail":"input reset"})");

    d.works = false;
    CHECK(!d.ask("click", R"({"x":1,"y":1,"modifiers":["ctrl"]})").get("ok")->flag);
    CHECK(d.calls.size() == 3 && d.calls[1] == "xdotool mouseup 1" && d.calls[2] == "xdotool keyup ctrl");

    const sfl::os::Host wayland = fake_host({{"WAYLAND_DISPLAY", "wayland-0"}, {"DISPLAY", ":0"}}, {});
    sfl::Json json;
    for (const char* request :
         {R"({"op":"click","args":{"x":1,"y":1}})", R"({"op":"move_cursor","args":{"x":1,"y":1}})",
          R"({"op":"drag","args":{"from_x":1,"from_y":1,"to_x":2,"to_y":2}})", R"({"op":"scroll","args":{"dy":1}})",
          R"({"op":"type_text","args":{"text":"a"}})", R"({"op":"paste","args":{"text":"a"}})",
          R"({"op":"key_combo","args":{"keys":["a"]}})", R"({"op":"key_hold","args":{"key":"a","down":true}})",
          R"({"op":"capture"})", R"({"op":"frame_hash"})"}) {
        CHECK(json_of(sfl::os::handle(request, wayland).json, json));
        CHECK(field(json, "error") == "unsupported");
    }
}

static void test_open_app() {
    Desktop d;
    d.tools = {"firefox", "google-chrome", "sh", "python3"};
    CHECK(d.sends("open_app", R"({"app_name":"firefox"})", {"firefox"}));
    CHECK(d.sends("open_app", R"({"app_name":"Google Chrome"})", {"google-chrome"}));
    for (const char* bad : {"", "/bin/ls", "a/b", "a\\\\b", "-h", "..", "a;b", "a$b", "a`b", "a|b", "a&b", "a>b", "a\\nb", "sh", "Bash",
                            "zsh", "dash", "python", "python3", "python3.11", "perl", "ruby", "node", "sudo", "rm", "dd",
                            "mkfs", "mkfs.ext4", "shutdown", "reboot"})
        CHECK(d.rejects("open_app", std::string("{\"app_name\":\"") + bad + "\"}"));
    CHECK(d.rejects("open_app", "{}") && d.rejects("open_app", R"({"app_name":"missing"})"));
    d.tools = {"gtk-launch"};
    CHECK(d.sends("open_app", R"({"app_name":"org.gnome.Calculator"})", {"gtk-launch org.gnome.Calculator"}));
}

static void test_capture() {
    Desktop d;
    CHECK(field(d.ask("capture", "{}"), "error") == "unsupported" && d.calls.empty());
    CHECK(field(d.ask("frame_hash", "{}"), "error") == "unsupported");
    CHECK(!d.ask("permissions", "{}").get("screen_recording")->flag);
    d.tools = {"scrot"};
    CHECK(d.ask("permissions", "{}").get("screen_recording")->flag);
    CHECK(field(d.ask("capture", "{}"), "error") == "failed");
    d.image = "\xFF\xD8\xFF\xE0";
    const sfl::Json frame = d.ask("capture", "{}");
    CHECK(field(frame, "width") == "1920" && field(frame, "height") == "1080" && field(frame, "bytes_b64") == "/9j/4A==");
    CHECK(d.calls == std::vector<std::string>{"scrot"});
    const sfl::Json hash = d.ask("frame_hash", "{}");
    CHECK(field(hash, "bytes_b64").empty() && field(hash, "content_hash") == field(frame, "content_hash"));
    CHECK(field(hash, "content_hash") == sfl::os::content_hash(d.image));
    const sfl::os::Host import_host = fake_host(
        {{"DISPLAY", ":0"}},
        {{"xdotool getdisplaygeometry", "1920 1080\n"},
         {"import -silent -window root -resize 48x30! -depth 8 gray:-", std::string(1440, 'g')}});
    sfl::os::Host piped = import_host;
    piped.has_tool = [](const std::string& t) { return t == "import"; };
    sfl::Json piped_hash;
    CHECK(json_of(sfl::os::handle(R"({"op":"frame_hash"})", piped).json, piped_hash));
    CHECK(field(piped_hash, "width") == "48" && field(piped_hash, "height") == "30" &&
          field(piped_hash, "content_hash") == sfl::os::content_hash(std::string(1440, 'g')));
    CHECK(sfl::os::content_hash("a") == "af63dc4c8601ec8c");
    CHECK(sfl::os::base64("") == "" && sfl::os::base64("a") == "YQ==" && sfl::os::base64("ab") == "YWI=" &&
          sfl::os::base64("abc") == "YWJj");
}

static sfl::os::Host atspi_host(std::map<std::string, std::string> vars, bool walked, const std::string& output,
                                std::vector<std::string>* calls = nullptr) {
    sfl::os::Host host = fake_host(
        vars, {{"xdotool getdisplaygeometry", "1920 1080\n"},
               {"xdotool getactivewindow", "77\n"},
               {"xdotool getwindowgeometry --shell 77", "WINDOW=77\nX=10\nY=20\nWIDTH=300\nHEIGHT=200\nSCREEN=0\n"},
               {"xdotool getwindowname 77", "Sign in\n"},
               {"xdotool getwindowpid 77", "42\n"}});
    const auto xdotool = host.run;
    host.run = [=](const std::vector<std::string>& args) {
        if (calls) calls->push_back(joined(args));
        if (args[0] != "python3") return xdotool(args);
        if (args.size() > 4) CHECK(args[4] == "42" && args[5] == "Sign in" && args[6] == "199" && args[7] == "12");
        return sfl::os::Output{walked, output};
    };
    return host;
}

static std::string node_line(const std::string& id, const std::string& parent, const std::string& role,
                             const std::string& title, const std::string& extra = R"("secure":false)") {
    return "{\"id\":\"" + id + "\",\"parent_id\":\"" + parent + "\",\"role\":\"" + role + "\",\"title\":\"" + title +
           "\",\"depth\":1,\"bounds\":{\"x\":1,\"y\":2,\"w\":3,\"h\":4},\"enabled\":true," + extra + "}\n";
}

static std::vector<sfl::Json> observed(const std::string& output, bool walked = true) {
    sfl::Json json;
    CHECK(json_of(sfl::os::handle(R"({"op":"observe"})", atspi_host({{"DISPLAY", ":0"}}, walked, output)).json, json));
    const sfl::Json* nodes = json.get("nodes");
    CHECK(nodes && !nodes->items.empty() && field(nodes->items[0], "id") == "x11:77" && !nodes->items[0].get("parent_id"));
    return nodes ? nodes->items : std::vector<sfl::Json>();
}

static bool flagged(const sfl::Json& json, const char* key) {
    const sfl::Json* found = json.get(key);
    CHECK(found && found->type == sfl::Json::Bool);
    return found && found->flag;
}

static void test_atspi_roles() {
    const std::pair<const char*, const char*> roles[] = {
        {"frame", "window"}, {"dialog", "dialog"}, {"alert", "dialog"}, {"push button", "button"}, {"button", "button"},
        {"toggle button", "button"}, {"entry", "text_field"}, {"text", "text_field"}, {"password text", "text_field"},
        {"text area", "text_area"}, {"terminal", "text_area"}, {"search box", "search_field"}, {"link", "link"},
        {"check menu item", "menu_item"}, {"page tab", "tab"}, {"check box", "check_box"}, {"Radio Button", "radio_button"},
        {"combo box", "combo_box"}, {"list box", "list"}, {"tree table", "list"}, {"table cell", "list_item"},
        {"label", "static_text"}, {"static", "static_text"}, {"icon", "image"}, {"panel", "group"},
        {"scroll pane", "scroll_area"}, {"tool bar", "toolbar"}, {"slider", "unknown"}, {"", "unknown"}};
    for (const auto& role : roles) CHECK(std::string(sfl::os::atspi_role(role.first)) == role.second);
    for (const char* wire : {"window", "dialog", "button", "text_field", "text_area", "search_field", "link", "menu_item", "tab",
                             "check_box", "radio_button", "combo_box", "list", "list_item", "static_text", "image", "group",
                             "scroll_area", "toolbar", "unknown"})
        CHECK(std::string(sfl::os::atspi_role(wire)) == wire);
}

static void test_atspi_tree() {
    const std::string tree =
        node_line("0", "", "panel", "") +
        node_line("0.0", "0", "push button", "Save \\\"it\\\"", R"("secure":false,"actions":["click",7,"press"])") +
        node_line("0.1", "0", "entry", "Name", R"("secure":false,"focused":true,"value":"Ada")") +
        node_line("0.2", "missing", "slider", "", R"("secure":false,"value":"")");
    const auto nodes = observed(tree);
    CHECK(nodes.size() == 5);
    if (nodes.size() != 5) return;
    CHECK(!flagged(nodes[0], "focused") && flagged(nodes[3], "focused") && !flagged(nodes[2], "focused"));
    CHECK(field(nodes[1], "id") == "atspi:77:0" && field(nodes[1], "parent_id") == "x11:77" && !nodes[1].get("value"));
    CHECK(field(nodes[2], "role") == "button" && field(nodes[2], "title") == "Save \"it\"" && flagged(nodes[2], "enabled"));
    CHECK(field(nodes[2], "parent_id") == "atspi:77:0" && field(*nodes[2].get("bounds"), "w") == "3");
    CHECK(nodes[2].get("actions")->items.size() == 2 && nodes[2].get("actions")->items[1].text == "press");
    CHECK(field(nodes[3], "role") == "text_field" && field(nodes[3], "value") == "Ada");
    CHECK(field(nodes[4], "parent_id") == "x11:77" && field(nodes[4], "role") == "unknown" && field(nodes[4], "value").empty());

    const auto wild = observed(
        R"({"id":"a","secure":false,"depth":99,"bounds":{"x":-1e99,"y":1e999,"w":-5,"h":2.6}})" "\n"
        R"({"id":"b","secure":false,"depth":-3,"bounds":[1]})" "\n");
    CHECK(wild.size() == 3);
    if (wild.size() != 3) return;
    const sfl::Json& bounds = *wild[1].get("bounds");
    CHECK(field(bounds, "x") == "-1000000" && field(bounds, "y") == "1000000" && field(bounds, "w") == "0" &&
          field(bounds, "h") == "3");
    CHECK(field(wild[1], "depth") == "12" && field(wild[2], "depth") == "1" && field(*wild[2].get("bounds"), "w") == "0");
}

static void test_atspi_redaction() {
    const std::string leak = R"("value":"hunter2","actions":["hunter2"])";
    const std::string clean = R"({"id":"0","role":"password text","title":"","depth":1,"bounds":{"x":1,"y":2,"w":3,"h":4},"secure":true})";
    for (const std::string& line :
         {clean + "\n", node_line("0", "", "password text", "hunter2", R"("secure":true,)" + leak),
          node_line("0", "", "password text", "hunter2", R"("secure":false,)" + leak),
          node_line("0", "", "entry", "hunter2", R"("secure":true,)" + leak), node_line("0", "", "entry", "hunter2", leak),
          node_line("0", "", "entry", "hunter2", R"("secure":"no",)" + leak)}) {
        const std::string children = node_line("0.0", "0", "label", "hunter2") + node_line("0.0.0", "0.0", "label", "hunter2");
        for (const std::string& output : {line + children, children + line}) {
            const auto nodes = observed(output);
            CHECK(nodes.size() == 2);
            if (nodes.size() != 2) continue;
            CHECK(flagged(nodes[1], "secure") && field(nodes[1], "title").empty() && !nodes[1].get("value"));
            CHECK(nodes[1].get("actions")->items.empty() && field(nodes[1], "role") == "text_field");
            CHECK(sfl::os::handle(R"({"op":"observe"})", atspi_host({{"DISPLAY", ":0"}}, true, output)).json.find("hunter2") ==
                  std::string::npos);
        }
    }
    const auto repeated = observed(node_line("0", "", "entry", "hunter2") + node_line("0", "", "entry", "", R"("secure":true)"));
    CHECK(repeated.size() == 2 && flagged(repeated[1], "secure") && field(repeated[1], "title").empty());

    sfl::os::Node node;
    node.id = "0";
    node.title = node.value = "hunter2";
    node.has_value = true;
    node.actions = {"hunter2"};
    sfl::os::Window root;
    root.id = "77";
    CHECK(sfl::os::node_json(node, root).find("hunter2") == std::string::npos);
    node.secure = false;
    CHECK(sfl::os::node_json(node, root).find("hunter2") != std::string::npos);
}

static void test_atspi_limits() {
    std::string many;
    for (int n = 0; n < 500; ++n) many += node_line(std::to_string(n), "", "label", "row");
    const auto capped = observed(many);
    CHECK(capped.size() == 200 && field(capped.back(), "id") == "atspi:77:198");

    const std::string good = node_line("0", "", "label", "ok");
    for (const std::string& empty : {std::string(), std::string("\n\n"), std::string("Traceback\n{\n[]\n{\"id\":7}\n{\"id\":\"\"}"),
                                     node_line("a", "b", "label", "") + node_line("b", "a", "label", "")}) {
        const auto nodes = observed(empty);
        CHECK(nodes.size() == 1 && flagged(nodes[0], "focused") && field(nodes[0], "title") == "Sign in");
    }
    CHECK(observed(good, false).size() == 1);
    CHECK(observed("junk\n" + good + good + good.substr(0, 40)).size() == 2);
}

static void test_wayland() {
    std::vector<std::string> calls;
    sfl::os::Host pure = atspi_host({{"WAYLAND_DISPLAY", "wayland-0"}, {"DISPLAY", ""}}, true, "", &calls);
    pure.has_tool = [](const std::string&) { return true; };
    sfl::Json json;
    CHECK(json_of(sfl::os::handle(R"({"op":"permissions"})", pure).json, json));
    CHECK(!flagged(json, "accessibility") && !flagged(json, "automation") && !flagged(json, "screen_recording"));
    CHECK(field(json, "note") == "Wayland session without XWayland DISPLAY is not supported; enable XWayland or run under X11");
    for (const char* request :
         {R"({"op":"observe"})", R"({"op":"cursor_pos"})", R"({"op":"element_at","args":{"x":1,"y":1}})",
          R"({"op":"click","args":{"x":1,"y":1}})", R"({"op":"move_cursor","args":{"x":1,"y":1}})",
          R"({"op":"drag","args":{"from_x":1,"from_y":1,"to_x":2,"to_y":2}})", R"({"op":"scroll","args":{"dy":1}})",
          R"({"op":"type_text","args":{"text":"a"}})", R"({"op":"paste","args":{"text":"a"}})",
          R"({"op":"key_combo","args":{"keys":["a"]}})", R"({"op":"key_hold","args":{"key":"a","down":true}})",
          R"({"op":"capture"})", R"({"op":"frame_hash"})"}) {
        CHECK(json_of(sfl::os::handle(request, pure).json, json));
        CHECK(!flagged(json, "ok") && field(json, "error") == "unsupported");
        CHECK(field(json, "detail") == "Wayland session without XWayland is not supported");
    }
    CHECK(calls.empty());

    sfl::os::Host nested = atspi_host({{"WAYLAND_DISPLAY", "wayland-0"}, {"DISPLAY", ":0"}}, true, "");
    nested.has_tool = [](const std::string&) { return true; };
    CHECK(json_of(sfl::os::handle(R"({"op":"permissions"})", nested).json, json));
    CHECK(flagged(json, "accessibility") && flagged(json, "automation") && !flagged(json, "screen_recording"));
    CHECK(field(json, "note").find("only X11 apps") != std::string::npos);
    CHECK(sfl::os::handle(R"({"op":"observe"})", nested).ok);
    CHECK(json_of(sfl::os::handle(R"({"op":"capture"})", nested).json, json) && field(json, "error") == "unsupported");
}

static void test_permission_notes() {
    const auto note = [](std::map<std::string, std::string> vars, bool walked, std::vector<std::string> tools, bool access) {
        sfl::os::Host host = vars.count("BROKEN") ? fake_host(vars, {}) : atspi_host(vars, walked, "");
        host.has_tool = [tools](const std::string& name) {
            for (const auto& tool : tools)
                if (tool == name) return true;
            return false;
        };
        sfl::Json json;
        CHECK(json_of(sfl::os::handle(R"({"op":"permissions"})", host).json, json));
        CHECK(flagged(json, "accessibility") == access && flagged(json, "automation") == access);
        return field(json, "note");
    };
    const auto has = [](const std::string& text, const char* part) { return text.find(part) != std::string::npos; };
    CHECK(has(note({{"DISPLAY", ":0"}}, true, {"xdotool", "python3", "scrot"}, true), "element tree via AT-SPI2"));
    CHECK(has(note({{"DISPLAY", ":0"}}, false, {"xdotool", "python3"}, true), "install python3 and python3-pyatspi"));
    CHECK(has(note({{"DISPLAY", ":0"}}, true, {"xdotool"}, true), "install python3 and python3-pyatspi"));
    CHECK(has(note({{"DISPLAY", ":0"}, {"BROKEN", "1"}}, true, {}, false), "install xdotool"));
    CHECK(has(note({{"DISPLAY", ":0"}, {"BROKEN", "1"}}, true, {"xdotool"}, false), "check DISPLAY"));
    CHECK(has(note({}, true, {"xdotool"}, false), "No X11 display"));
}

int main() {
    test_commands();
    test_line_buffer();
    test_sessions();
    test_urls();
    test_scripts();
    test_input();
    test_open_app();
    test_capture();
    test_os_bridge();
    test_atspi_roles();
    test_atspi_tree();
    test_atspi_redaction();
    test_atspi_limits();
    test_wayland();
    test_permission_notes();
    if (failures) return 1;
    std::puts("core_test: ok");
    return 0;
}
