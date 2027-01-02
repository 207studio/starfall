#include "os_bridge_core.h"
#include <cstdio>
#include <iterator>

namespace {

int checks = 0, failures = 0;

#define CHECK(condition)                                                  \
    do {                                                                  \
        ++checks;                                                         \
        if (!(condition)) {                                               \
            ++failures;                                                   \
            std::printf("%s:%d: %s\n", __FILE__, __LINE__, #condition);   \
        }                                                                 \
    } while (0)

sfb::Request request(const std::string& line) {
    sfb::Request r;
    std::string error;
    const bool ok = sfb::parse_request(line, r, error);
    if (!ok) std::printf("unparsed: %s (%s)\n", line.c_str(), error.c_str());
    CHECK(ok);
    return r;
}

sfo::Json json(const std::string& source) {
    sfo::Json out;
    CHECK(sfo::JsonParser::parse(source, out));
    return out;
}

void realtime() {
    auto r = request(R"({"op":"wait_frame_change"})");
    CHECK(r.op == sfb::Op::WaitFrameChange && !r.since_hash && r.timeout_ms == 400);
    r = request(R"({"op":"wait_frame_change","args":{"since_hash":"abc","timeout_ms":12345}})");
    CHECK(r.since_hash == "abc" && r.timeout_ms == 10000);
    CHECK(request(R"({"op":"wait_frame_change","args":{"timeout_ms":-2}})").timeout_ms == 0);
    CHECK(request(R"({"op":"wait_frame_change","args":{"timeout_ms":2.5}})").timeout_ms == 2);
    const auto result = json(sfb::change_json(true, "abcdef", 17, 33));
    CHECK(result.get("changed")->boolean && result.get("seq")->number == 33 && result.get("elapsed_ms")->number == 17);
    CHECK(result.get("content_hash")->text == "abcdef");
    const std::uint8_t pixel[] = {50, 30, 20, 255};
    std::vector<unsigned char> bgra;
    for (int i = 0; i < 48 * 30; ++i) bgra.insert(bgra.end(), std::begin(pixel), std::end(pixel));
    CHECK(sfb::desktop_hash(pixel, 1, 1) == sfb::gray_hash(bgra.data(), 48 * 30));
    bgra[0] = 255;
    CHECK(sfb::desktop_hash(pixel, 1, 1) != sfb::desktop_hash(bgra.data(), 48, 30));
    CHECK(sfb::desktop_hash(nullptr, 0, 0).empty());
    std::vector<std::uint8_t> pitched(30 * (48 * 4 + 16), 0xAA);
    for (int y = 0; y < 30; ++y)
        std::memcpy(pitched.data() + static_cast<std::size_t>(y) * (48 * 4 + 16),
                    bgra.data() + static_cast<std::size_t>(y) * (48 * 4), 48 * 4);
    CHECK(sfb::desktop_hash(pitched.data(), 48, 30, 48 * 4 + 16) == sfb::desktop_hash(bgra.data(), 48, 30));
    CHECK(sfb::desktop_hash(pitched.data(), 48, 30, 48 * 4 - 4).empty());
    CHECK(request(R"({"op":"stop_stream"})").op == sfb::Op::StopStream);
    CHECK(request(R"({"op":"stop_stream","args":{}})").op == sfb::Op::StopStream);
    CHECK(sfb::known_op("stop_stream") && sfb::ok_json() == R"({"ok":true})");
    CHECK(request(R"({"op":"audio_start","args":{"source":"mic"}})").op == sfb::Op::AudioStart);
    CHECK(request(R"({"op":"audio_stop"})").op == sfb::Op::AudioStop);
    CHECK(request(R"({"op":"audio_poll"})").op == sfb::Op::AudioPoll);
    CHECK(sfb::audio_poll_json(0, false, {}) == R"({"audio_level":0,"running":false,"segments":[]})");
    const auto audio = json(sfb::audio_poll_json(81, true, {{1, 2, "a\""}, {3, 4, "b"}}));
    CHECK(audio.get("running")->boolean && audio.get("audio_level")->number == 81);
    CHECK(audio.get("segments")->items.size() == 2 && audio.get("segments")->items[0].get("text")->text == "a\"");
    const std::int16_t samples[] = {-16384, 16384};
    CHECK(sfb::pcm_rms(samples, 2) == 0.5 && sfb::pcm_rms(nullptr, 88) == 0);
    CHECK(sfb::audio_level(0) == 0 && sfb::audio_level(0.001) == 0);
    CHECK(sfb::audio_level(1) == 100 && sfb::audio_level(2) == 100);
    CHECK(sfb::audio_level(0.5) > sfb::audio_level(0.1));
    sfb::VoiceActivity vad;
    CHECK(!vad.append(29, 8000) && !vad.length);
    CHECK(!vad.append(30, 160) && vad.length == 160);
    CHECK(!vad.append(0, 7999) && vad.quiet == 7999);
    CHECK(!vad.append(55, 160) && !vad.quiet);
    CHECK(!vad.append(0, 7999) && vad.append(0, 1));
    vad = {};
    CHECK(!vad.append(100, 12 * sfb::kMicRate - 1) && vad.append(100, 1));
    CHECK(json(sfb::audio_json(true, false, true)).get("local_stt_ready")->boolean);
    CHECK(!request(R"({"op":"click","args":{"x":1,"y":2}})").speed);
    r = request(R"({"op":"set_cursor_speed","args":{"speed":"slow"}})");
    CHECK(r.op == sfb::Op::SetCursorSpeed && r.speed->steps == 28 && r.speed->duration_ms == 320);
    r = request(R"({"op":"click","args":{"x":1,"y":2,"speed":"normal"}})");
    CHECK(r.speed->steps == 16 && r.speed->duration_ms == 160);
    r = request(R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4,"speed":"fast"}})");
    CHECK(r.speed->steps == 8 && r.speed->duration_ms == 70);
    r = request(R"({"op":"move_cursor","args":{"x":0,"y":10,"speed":"instant"}})");
    CHECK(!r.speed->steps && !r.speed->duration_ms);
    CHECK(!sfb::parse_cursor_speed("quick"));
    const auto points = sfb::glide_points({-32, 64}, {32, 0}, 4);
    CHECK(points.size() == 4 && points[0].x == 5 && points[1].y == 8 && points[2].x == 31);
    CHECK(points.back().x == 32 && points.back().y == 0);
    CHECK(sfb::glide_points({}, {}, 0).empty());
    const auto negative = sfb::glide_points({0, 5}, {-100, 5}, 8);
    CHECK(negative.back().x == -100 && negative.back().y == 5);
    for (std::size_t i = 1; i < negative.size(); ++i)
        CHECK(negative[i].x <= negative[i - 1].x && negative[i].y == 5);
    for (const char* bad : {R"({"op":"audio_start"})", R"({"op":"audio_start","args":{"source":"speaker"}})",
                            R"({"op":"audio_start","args":{"source":2}})", R"({"op":"wait_frame_change","args":{"since_hash":3}})",
                            R"({"op":"wait_frame_change","args":{"timeout_ms":"5"}})", R"({"op":"set_cursor_speed"})",
                            R"({"op":"set_cursor_speed","args":{"speed":"turbo"}})", R"({"op":"click","args":{"x":0,"y":1,"speed":2}})",
                            R"({"op":"move_cursor","args":{"x":0,"y":1,"speed":"bad"}})",
                            R"({"op":"drag","args":{"from_x":0,"from_y":1,"to_x":2,"to_y":3,"speed":"bad"}})",
                            R"({"op":"stop_stream","args":[]})"}) {
        std::string error, op;
        CHECK(!sfb::parse_request(bad, r, error, &op));
        CHECK(sfb::rejection_json(op, error).find("invalid arguments") != std::string::npos);
    }
}

void parsing() {
    for (const char* op : {"permissions", "observe", "capture", "audio_caps", "frame_hash", "reset_input"})
        request(std::string("{\"op\":\"") + op + "\"}");
    sfb::Request r = request(R"({"op":"click","args":{"x":-5,"y":6,"button":"right","clicks":2}})");
    CHECK(r.op == sfb::Op::Click && r.point.x == -5 && r.point.y == 6 && r.button == sfb::Button::Right && r.clicks == 2);
    r = request(R"({"op":"click","args":{"x":1,"y":2}})");
    CHECK(r.button == sfb::Button::Left && r.clicks == 1 && r.modifiers.empty());
    r = request(R"({"op":"click","args":{"x":1,"y":2,"modifiers":["shift","Cmd"]}})");
    CHECK(r.modifiers.size() == 2 && r.modifiers[0] == "shift" && r.modifiers[1] == "Cmd");
    CHECK(request(R"({"op":"click","args":{"x":1,"y":2,"modifiers":[]}})").modifiers.empty());
    CHECK(request(R"({"op":"click","args":{"x":1,"y":2,"modifiers":null}})").modifiers.empty());
    CHECK(request(R"({"op":"move_cursor","args":{"x":3,"y":4}})").point.y == 4);
    CHECK(request(R"({"op":"move_cursor","args":{"x":2.5,"y":-0.4}})").point.x == 3);
    r = request(R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4}})");
    CHECK(r.from.x == 1 && r.from.y == 2 && r.to.x == 3 && r.to.y == 4);
    CHECK(r.button == sfb::Button::Left && r.modifiers.empty());
    r = request(R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4,"button":"middle","modifiers":["shift"]}})");
    CHECK(r.button == sfb::Button::Middle && r.modifiers.size() == 1);
    CHECK(request(R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4,"button":"right"}})").button == sfb::Button::Right);
    r = request(R"({"op":"key_hold","args":{"key":"space","down":true}})");
    CHECK(r.op == sfb::Op::KeyHold && r.key == "space" && r.down);
    CHECK(!request(R"({"op":"key_hold","args":{"key":"space","down":false}})").down);
    CHECK(request(R"({"op":"frame_hash"})").op == sfb::Op::FrameHash);
    CHECK(request(R"({"op":"reset_input","args":{}})").op == sfb::Op::ResetInput);
    r = request(R"({"op":"scroll","args":{"dx":0,"dy":-3}})");
    CHECK(r.dy == -3 && !r.has_point);
    r = request(R"({"op":"scroll","args":{"dy":1,"point":{"x":7,"y":8}}})");
    CHECK(r.has_point && r.point.x == 7);
    r = request(R"({"op":"scroll","args":{"dy":-3,"x":5,"y":6,"modifiers":["ctrl"]}})");
    CHECK(r.has_point && r.point.y == 6 && r.modifiers.size() == 1 && r.modifiers[0] == "ctrl");
    r = request(R"({"op":"type_text","args":{"text":"a\n\uacf5","submit":true}})");
    CHECK(r.text == "a\n\xea\xb3\xb5" && r.submit);
    CHECK(request(R"({"op":"paste","args":{"text":"p"}})").text == "p");
    CHECK(request(R"({"op":"key_combo","args":{"keys":["ctrl","v"]}})").keys.size() == 2);
    CHECK(request(R"({"op":"open_app","args":{"app_name":"Notepad"}})").app_name == "Notepad");
    CHECK(request(R"({"op":"open_url","args":{"url":"https://a.example"}})").url == "https://a.example");
    CHECK(request(R"({"op":"ax_action","args":{"node_id":"n1","action":"press"}})").action == "press");
    CHECK(request(R"({"op":"ax_set_value","args":{"node_id":"n1","value":"v"}})").value == "v");

    for (const char* bad : {"", "nope", "[]", "{}", R"({"op":"format_disk"})", R"({"op":"click","args":[]})",
                            R"({"op":"click","args":{"x":1}})", R"({"op":"click","args":{"x":1e99,"y":2}})",
                            R"({"op":"click","args":{"x":1,"y":2,"button":"back"}})",
                            R"({"op":"click","args":{"x":1,"y":2,"clicks":0}})",
                            R"({"op":"click","args":{"x":1,"y":2,"clicks":4000000000}})",
                            R"({"op":"move_cursor"})", R"({"op":"drag","args":{"from_x":1}})",
                            R"({"op":"scroll","args":{"dy":100001}})", R"({"op":"scroll","args":{"x":1}})",
                            R"({"op":"type_text","args":{"text":1}})", R"({"op":"type_text","args":{"text":"a","submit":"yes"}})",
                            R"({"op":"key_combo","args":{"keys":[]}})", R"({"op":"key_combo","args":{"keys":["a",1]}})",
                            R"({"op":"click","args":{"x":1,"y":2,"modifiers":"shift"}})",
                            R"({"op":"click","args":{"x":1,"y":2,"modifiers":["a"]}})",
                            R"({"op":"scroll","args":{"dy":1,"modifiers":[1]}})",
                            R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4,"button":"back"}})",
                            R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4,"modifiers":["nope"]}})",
                            R"({"op":"key_hold","args":{"key":"space"}})", R"({"op":"key_hold","args":{"down":true}})",
                            R"({"op":"key_hold","args":{"key":"space","down":"yes"}})",
                            R"({"op":"open_url"})", R"({"op":"observe"}x)"}) {
        sfb::Request junk;
        std::string error;
        CHECK(!sfb::parse_request(bad, junk, error));
        CHECK(!error.empty());
    }
}

void guards() {
    for (const char* good : {"http://a.example", "https://a.example/p?q=1#f", "HTTPS://A.EXAMPLE", "http://127.0.0.1:80/"})
        CHECK(sfb::safe_url(good));
    for (const char* bad : {"", "file:///C:/Windows", "javascript:alert(1)", "data:text/html,x", "ms-settings:", "ftp://a",
                            "http:/a", "http://", "http:///x", "https://?q", " https://a", "https://a b", "https://a\n",
                            "https:\\\\a", "https://a\"b", "C:\\x.exe", "www.example.com"})
        CHECK(!sfb::safe_url(bad));
    for (const char* good : {"Notepad", "calc.exe", "Google Chrome", "Visual Studio Code", "\xea\xb3\x84", "Format Factory", "cmder",
                             "Regex Tester"})
        CHECK(sfb::safe_app_name(good));
    for (const char* bad : {"", "..\\x", "/bin/ls", "C:x", "-a", "file:x", "http://a", "x.bat", "X.PS1", "a.lnk", "%TEMP%",
                            "a*", "x.bat.", "x ", "a\tb"})
        CHECK(!sfb::safe_app_name(bad));
    for (const char* bad : {"cmd", "powershell", "pwsh", "wscript", "cscript", "mshta", "reg", "regedit", "diskpart", "shutdown",
                            "rundll32", "msiexec", "bcdedit", "certutil", "bitsadmin"}) {
        CHECK(!sfb::safe_app_name(bad));
        CHECK(!sfb::safe_app_name(std::string(bad) + ".exe"));
    }
    for (const char* bad : {"format", "format.com", "CMD", "PowerShell.EXE"}) CHECK(!sfb::safe_app_name(bad));
    sfb::NodeRef node;
    CHECK(sfb::parse_node_id("hwnd:42", node) && node.window == 42 && node.runtime.empty());
    CHECK(sfb::parse_node_id("uia:42:7.-3.9", node) && node.window == 42 && node.runtime == "7.-3.9");
    for (const char* bad : {"", "n1", "hwnd:", "hwnd:0", "hwnd:4x", "uia:42", "uia:42:", "uia::1", "uia:42:a"})
        CHECK(!sfb::parse_node_id(bad, node));
}

void keys() {
    sfb::Key key;
    CHECK(sfb::map_key("A", key) && key.vk == 'A' && !key.modifier);
    CHECK(sfb::map_key("7", key) && key.vk == '7');
    CHECK(sfb::map_key("Return", key) && key.vk == 0x0D);
    CHECK(sfb::map_key("cmd", key) && key.vk == 0x11 && key.modifier);
    CHECK(sfb::map_key("meta", key) && key.vk == 0x11);
    CHECK(sfb::map_key("win", key) && key.vk == 0x5B);
    CHECK(sfb::map_key("option", key) && key.vk == 0x12);
    CHECK(sfb::map_key("left", key) && key.vk == 0x25 && key.extended);
    CHECK(sfb::map_key("F12", key) && key.vk == 0x7B);
    CHECK(sfb::map_key("del", key) && key.vk == 0x2E && key.extended && !key.modifier);
    CHECK(sfb::is_modifier("Shift") && sfb::is_modifier("option") && !sfb::is_modifier("a") && !sfb::is_modifier("nope"));
    for (const char* bad : {"", "ab", "f0", "f25", "f01", "hyper"}) CHECK(!sfb::map_key(bad, key));
    sfb::Stroke stroke;
    CHECK(sfb::map_combo({"Command", "shift", "t"}, stroke) && stroke.modifiers.size() == 2 && stroke.keys[0].vk == 'T');
    CHECK(sfb::map_combo({"browser_back"}, stroke) && stroke.modifiers[0].vk == 0x12 && stroke.keys[0].vk == 0x25);
    CHECK(sfb::map_combo({"mute"}, stroke) && stroke.keys[0].vk == 0xAD);
    CHECK(sfb::map_combo({"win"}, stroke) && stroke.keys.empty());
    CHECK(!sfb::map_combo({}, stroke));
    CHECK(!sfb::map_combo({"ctrl", "mute"}, stroke));
    CHECK(!sfb::map_combo({"ctrl", "nope"}, stroke));
}

void responses() {
    CHECK(sfb::classify("Edit", 0x20).secure);
    CHECK(sfb::classify("WindowsForms10.EDIT.app.0", 0x20).secure);
    CHECK(std::string(sfb::classify("Edit", 0x04).role) == "text_area");
    CHECK(std::string(sfb::classify("Button", 3).role) == "check_box");
    CHECK(std::string(sfb::classify("Chrome_WidgetWin_1", 0).role) == "unknown");

    const std::pair<int, const char*> roles[] = {
        {50000, "button"}, {50002, "check_box"}, {50003, "combo_box"}, {50004, "text_field"}, {50005, "link"}, {50006, "image"},
        {50007, "list_item"}, {50008, "list"}, {50011, "menu_item"}, {50013, "radio_button"}, {50014, "scroll_area"},
        {50019, "tab"}, {50020, "static_text"}, {50021, "toolbar"}, {50026, "group"}, {50032, "window"}, {50033, "group"},
        {50025, "unknown"}, {49999, "unknown"}, {50041, "unknown"}};
    for (const auto& role : roles) CHECK(std::string(sfb::uia_role(role.first)) == role.second);
    static const char* const wire[] = {"window", "button", "text_field", "text_area", "search_field", "link", "menu_item", "tab",
                                       "check_box", "radio_button", "combo_box", "list", "list_item", "static_text", "image",
                                       "group", "scroll_area", "toolbar", "dialog", "unknown"};
    for (int type = 50000; type <= 50040; ++type)
        CHECK(std::find(std::begin(wire), std::end(wire), std::string(sfb::uia_role(type))) != std::end(wire));
    CHECK(sfb::interactive("button") && sfb::interactive("text_area") && !sfb::interactive("group"));

    sfb::Snapshot s;
    s.window_id = 131842;
    s.app_name = "a\"b";
    s.display = {1920, 1080};
    sfb::Node secret;
    secret.id = "n1";
    secret.role = "text_field";
    secret.secure = true;
    secret.has_value = true;
    secret.value = "hunter2";
    s.nodes.push_back(secret);
    const std::string out = sfb::snapshot_json(s);
    CHECK(out.find("hunter2") == std::string::npos);
    const sfo::Json tree = json(out);
    for (const char* field : {"seq", "timestamp_ms", "app_name", "app_pid", "window_id", "window_title", "window_bounds", "display", "nodes",
                              "content_hash"})
        CHECK(tree.get(field));
    CHECK(tree.get("window_id")->number == 131842);
    CHECK(tree.get("app_name")->text == "a\"b" && tree.get("display")->get("width_px")->number == 1920);
    CHECK(tree.get("nodes")->items.size() == 1 && tree.get("nodes")->items[0].get("secure")->boolean);

    CHECK(json(sfb::permissions_json(false, false)).get("accessibility")->boolean == false);
    CHECK(json(sfb::audio_json(true, false)).get("mic_available")->boolean);
    const sfo::Json frame = json(sfb::frame_json(2, 3, 0.5, {'f', 'o', 'o', 'b'}));
    CHECK(frame.get("height")->number == 3 && frame.get("scale_factor")->number == 0.5);
    CHECK(frame.get("bytes_b64")->text == "Zm9vYg==" && frame.get("content_hash")->text.size() == 16);
    const sfo::Json hashed = json(sfb::frame_json(sfb::kHashWidth, sfb::kHashHeight, 1, "", "0123456789abcdef"));
    CHECK(hashed.get("width")->number == 48 && hashed.get("height")->number == 30 && hashed.get("bytes_b64")->text.empty());
    CHECK(hashed.get("content_hash")->text == "0123456789abcdef");
    const unsigned char dark[] = {0, 0, 0, 0, 255, 255, 255, 0}, padded[] = {0, 0, 0, 9, 255, 255, 255, 9};
    const unsigned char light[] = {255, 255, 255, 0, 255, 255, 255, 0};
    CHECK(sfb::gray_hash(dark, 2) == sfb::gray_hash(padded, 2) && sfb::gray_hash(dark, 2) != sfb::gray_hash(light, 2));
    CHECK(json(sfb::outcome_json(true, sfb::rung_of(sfb::Op::KeyHold), "x")).get("rung")->text == "hid_coordinate");
    CHECK(json(sfb::outcome_json(true, sfb::rung_of(sfb::Op::OpenUrl), "x")).get("rung")->text == "browser");
    CHECK(json(sfb::rejection_json("", "x")).get("error")->text == "invalid_request");
    CHECK(json(sfb::rejection_json("nope", "x")).get("detail")->text == "unknown op: nope");
    CHECK(json(sfb::rejection_json("ax_set_value", "x")).get("rung")->text == "ax_attribute");
    CHECK(json(sfb::outcome_json(false, sfb::rung_of(sfb::Op::OpenApp), "x")).get("rung")->text == "post_to_pid");
    CHECK(sfb::hex64(sfb::fnv1a("", 0)) == "cbf29ce484222325");
}

void cursor_aware() {
    CHECK(request(R"({"op":"cursor_pos"})").op == sfb::Op::CursorPos);
    CHECK(request(R"({"op":"quit"})").op == sfb::Op::Quit);
    const sfb::Request at = request(R"({"op":"element_at","args":{"x":-5,"y":7}})");
    CHECK(at.op == sfb::Op::ElementAt && at.has_point && at.point.x == -5 && at.point.y == 7);
    const sfb::Request here = request(R"({"op":"element_at"})");
    CHECK(here.op == sfb::Op::ElementAt && !here.has_point);
    CHECK(request(R"({"op":"element_at","args":{"point":{"x":1,"y":2}}})").point.y == 2);
    for (const char* bad : {R"({"op":"element_at","args":{"x":1}})",
                            R"({"op":"element_at","args":{"x":"1","y":2}})"}) {
        sfb::Request junk;
        std::string error;
        CHECK(!sfb::parse_request(bad, junk, error));
        CHECK(!error.empty());
    }

    CHECK(json(sfb::rejection_json("element_at", "x")).get("error")->text == "invalid_request");
    CHECK(sfb::quit_json() == R"({"ok":true})");
    CHECK(sfb::cursor_json({-3, 4}) == R"({"x":-3,"y":4})");
    sfb::Element e;
    e.app_name = "notepad";
    e.window_title = "a\nb";
    e.role = "text_field";
    e.title = "t";
    e.value = "v\"w";
    e.bounds = {-1, 2, 3, 4};
    e.window_id = 77;
    const std::string shown = sfb::element_json(e);
    CHECK(shown.find('\n') == std::string::npos);
    CHECK(json(shown).get("window_title")->text == "a\nb" && json(shown).get("value")->text == "v\"w");
    CHECK(json(shown).get("bounds")->get("x")->number == -1 && json(shown).get("bounds")->get("h")->number == 4);
    CHECK(!json(shown).get("secure")->boolean && json(shown).get("window_id")->number == 77);
    e.secure = true;
    e.title = "hunter2";
    e.value = "hunter2";
    const std::string masked = sfb::element_json(e);
    CHECK(masked.find("hunter2") == std::string::npos);
    CHECK(json(masked).get("secure")->boolean && json(masked).get("value")->text.empty());
}

}

int main() {
    realtime();
    parsing();
    guards();
    keys();
    responses();
    cursor_aware();
    std::printf("%d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}
