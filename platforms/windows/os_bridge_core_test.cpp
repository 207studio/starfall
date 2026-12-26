#include "os_bridge_core.h"
#include <cstdio>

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

void parsing() {
    for (const char* op : {"permissions", "observe", "capture", "audio_caps"})
        request(std::string("{\"op\":\"") + op + "\"}");
    sfb::Request r = request(R"({"op":"click","args":{"x":-5,"y":6,"button":"right","clicks":2}})");
    CHECK(r.op == sfb::Op::Click && r.point.x == -5 && r.point.y == 6 && r.button == sfb::Button::Right && r.clicks == 2);
    r = request(R"({"op":"click","args":{"x":1,"y":2}})");
    CHECK(r.button == sfb::Button::Left && r.clicks == 1);
    CHECK(request(R"({"op":"move_cursor","args":{"x":3,"y":4}})").point.y == 4);
    CHECK(request(R"({"op":"move_cursor","args":{"x":2.5,"y":-0.4}})").point.x == 3);
    r = request(R"({"op":"drag","args":{"from_x":1,"from_y":2,"to_x":3,"to_y":4}})");
    CHECK(r.from.x == 1 && r.from.y == 2 && r.to.x == 3 && r.to.y == 4);
    r = request(R"({"op":"scroll","args":{"dx":0,"dy":-3}})");
    CHECK(r.dy == -3 && !r.has_point);
    r = request(R"({"op":"scroll","args":{"dy":1,"point":{"x":7,"y":8}}})");
    CHECK(r.has_point && r.point.x == 7);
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
    for (const char* good : {"Notepad", "calc.exe", "Google Chrome", "Visual Studio Code", "\xea\xb3\x84"})
        CHECK(sfb::safe_app_name(good));
    for (const char* bad : {"", "..\\x", "/bin/ls", "C:x", "-a", "file:x", "http://a", "x.bat", "X.PS1", "a.lnk", "%TEMP%",
                            "a*", "x.bat.", "x ", "a\tb"})
        CHECK(!sfb::safe_app_name(bad));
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

    sfb::Snapshot s;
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
    for (const char* field : {"seq", "timestamp_ms", "app_name", "app_pid", "window_title", "window_bounds", "display", "nodes",
                              "content_hash"})
        CHECK(tree.get(field));
    CHECK(tree.get("app_name")->text == "a\"b" && tree.get("display")->get("width_px")->number == 1920);
    CHECK(tree.get("nodes")->items.size() == 1 && tree.get("nodes")->items[0].get("secure")->boolean);

    CHECK(json(sfb::permissions_json(false, false)).get("accessibility")->boolean == false);
    CHECK(json(sfb::audio_json(true, false)).get("mic_available")->boolean);
    const sfo::Json frame = json(sfb::frame_json(2, 3, 0.5, {'f', 'o', 'o', 'b'}));
    CHECK(frame.get("height")->number == 3 && frame.get("scale_factor")->number == 0.5);
    CHECK(frame.get("bytes_b64")->text == "Zm9vYg==" && frame.get("content_hash")->text.size() == 16);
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
    const std::string shown = sfb::element_json(e);
    CHECK(shown.find('\n') == std::string::npos);
    CHECK(json(shown).get("window_title")->text == "a\nb" && json(shown).get("value")->text == "v\"w");
    CHECK(json(shown).get("bounds")->get("x")->number == -1 && json(shown).get("bounds")->get("h")->number == 4);
    CHECK(!json(shown).get("secure")->boolean);
    e.secure = true;
    e.title = "hunter2";
    e.value = "hunter2";
    const std::string masked = sfb::element_json(e);
    CHECK(masked.find("hunter2") == std::string::npos);
    CHECK(json(masked).get("secure")->boolean && json(masked).get("value")->text.empty());
}

}

int main() {
    parsing();
    guards();
    keys();
    responses();
    cursor_aware();
    std::printf("%d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}
