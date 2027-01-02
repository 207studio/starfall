#include <cstdio>
#include "overlay_core.h"

static int checks = 0;
static int failures = 0;
#define CHECK(x) do { ++checks; if (!(x)) { ++failures; std::printf("FAIL line %d: %s\n", __LINE__, #x); } } while (0)

using namespace sfo;

namespace {

double ruler(const std::string& text, Font font) {
    const double size = font == Font::Title ? 15 : font == Font::Hint ? 14 : 12;
    double width = 0;
    for (std::size_t i = 0; i < text.size(); i = glyph_end(text, i))
        width += static_cast<unsigned char>(text[i]) >= 0xE0 ? size : size * 0.55;
    return width;
}

struct Desk : Host {
    Vec2 cursor{1270, 790};
    Vec2 pointer() override { return cursor; }
    Display display_at(Vec2 p) override { return {{p.x < 0 ? -1280.0 : 0.0, 0, 1280, 800}, 1}; }
    double text_width(const std::string& t, Font f) override { return ruler(t, f); }
};

Command command(const std::string& line) {
    Command c;
    const bool ok = parse_command(line, c);
    if (!ok) std::printf("unparsed: %s\n", line.c_str());
    CHECK(ok);
    return c;
}

void annotations() {
    CHECK(parse_hex_rgba("#aBcDEF", 0) == 0xffabcdefu);
    CHECK(parse_hex_rgba("#11223344", 0) == 0x44112233u);
    CHECK(parse_hex_rgba("#00000000", 1) == 0);
    for (const auto* bad : {"", "#fff", "aaaaaaa", "#12345g", "#ffabcd0", "#abcd ef", "#ffffffgg"})
        CHECK(parse_hex_rgba(bad, 42) == 42);
    const std::string prefix = R"({"type":"annotate","display":{"x":-1280,"y":0,"w":1280,"h":800},"items":)";
    const Command marks = command(prefix +
        R"([{"kind":"circle","point":{"x":-200,"y":44}},{"kind":"circle","rect":{"x":1,"y":2,"w":3,"h":4}},)"
        R"({"kind":"arrow","from":{"x":7,"y":8},"to":{"x":9,"y":10},"color":"#ffff00"},)"
        R"({"kind":"box","rect":{"x":0,"y":1,"w":3,"h":4}},)"
        R"({"kind":"text","text":"Hello","point":{"x":11,"y":12},"bg_color":"#223344aa"}]})");
    CHECK(marks.kind == CommandKind::Annotate && marks.has_display && marks.items.size() == 5 && marks.ttl_ms == 4000);
    CHECK(marks.items[0].kind == AnnotationKind::Circle && marks.items[0].point->x == -200 && !marks.items[0].rect);
    CHECK(marks.items[0].color == "#d6a43a" && marks.items[0].bg_color == "#111827cc");
    CHECK(marks.items[1].rect->w == 3 && !marks.items[1].point);
    CHECK(marks.items[2].kind == AnnotationKind::Arrow && marks.items[2].from->y == 8 && marks.items[2].to->x == 9);
    CHECK(marks.items[2].color == "#ffff00" && marks.items[3].kind == AnnotationKind::Box && marks.items[3].rect->h == 4);
    CHECK(marks.items[4].kind == AnnotationKind::Text && marks.items[4].text == "Hello" && marks.items[4].bg_color == "#223344aa");
    Command rejected;
    CHECK(!parse_command(R"({"type":"annotate","items":[]})", rejected));
    for (const char* bad : {"{}}", R"([],"ttl_ms":-1})", R"([],"ttl_ms":1.5})", R"([{"kind":"bogus"}]})",
                            R"([{"kind":"box"}]})", R"([{"kind":"text","point":{"x":1,"y":1}}]})",
                            R"([{"kind":"circle","point":{"x":1}}]})", R"([{"kind":"arrow","from":{"x":1,"y":2}}]})"})
        CHECK(!parse_command(prefix + bad, rejected));
    Desk desk;
    Stage stage;
    stage.apply(marks, desk, 10);
    CHECK(stage.visible && stage.annotations_only && stage.annotations_display.area.x == -1280);
    CHECK(std::fabs(stage.wake(10) - (4.0 - kAnnotationFade)) < 1e-9 && stage.wake(10) > kCalmFrame);
    CHECK(stage.wake(13.82) == kCalmFrame && stage.wake(13.9) > 0);
    CHECK(stage.wake(13.99) > 0 && stage.wake(13.99) < kCalmFrame);
    stage.settle(14);
    CHECK(!stage.visible && stage.annotations.empty() && stage.wake(14) == kNeverWake);
    const auto clear = command(R"({"type":"clear_annotations"})");
    CHECK(clear.kind == Kind::ClearAnnotations);
    for (const auto kind : {Kind::ClearAnnotations, Kind::Hide, Kind::Dismiss, Kind::Quit}) {
        Stage alone;
        alone.apply(marks, desk, 1);
        Command end;
        end.kind = kind;
        alone.apply(end, desk, 2);
        CHECK(alone.annotations.empty() && !alone.visible && !alone.fading);
    }
    stage.apply(marks, desk, 20);
    stage.apply(command(R"({"type":"summon"})"), desk, 21);
    stage.apply(clear, desk, 22);
    CHECK(stage.visible && !stage.annotations_only && stage.annotations.empty());
    stage.apply(command(prefix + R"([{"kind":"circle","point":{"x":1,"y":2}}],"ttl_ms":250})"), desk, 30);
    CHECK(stage.annotations.size() == 1 && stage.wake(30.2) > 0);
    stage.settle(30.25);
    CHECK(stage.visible && stage.annotations.empty());
    stage.apply(marks, desk, 32);
    stage.apply(command(prefix + "[]}"), desk, 33);
    CHECK(stage.annotations.empty() && stage.visible);
    stage.apply(command(R"({"type":"hide"})"), desk, 34);
    stage.apply(command(prefix + R"([{"kind":"circle","point":{"x":1,"y":2}}],"ttl_ms":0})"), desk, 35);
    CHECK(!stage.visible && stage.annotations.empty());
    stage.apply(marks, desk, 36);
    stage.apply(marks, desk, 39);
    CHECK(stage.annotations_since == 39 && stage.annotations_ttl == 4 && stage.wake(40) > kCalmFrame);
    CHECK(std::fabs(stage.wake(40) - (3.0 - kAnnotationFade)) < 1e-9);
    CHECK(stage.wake(43) == kNeverWake && !stage.visible);
    stage.apply(command(R"({"type":"summon"})"), desk, 50);
    CHECK(stage.wake(50 + kRestAfter) == kNeverWake);
    stage.apply(marks, desk, 60);
    CHECK(!stage.annotations_only && std::fabs(stage.wake(60) - (4.0 - kAnnotationFade)) < 1e-9);
    CHECK(stage.wake(63.9) == kCalmFrame && stage.wake(64) == kNeverWake && stage.visible && stage.annotations.empty());
}

void double_escape() {
    DoubleEscDetector detector;
    CHECK(!detector.on_key_down(27, 0));
    CHECK(detector.on_key_down(27, 0.4));
    CHECK(!detector.on_key_down(27, 0.5));
    CHECK(!detector.on_key_down(27, 0.901));
    CHECK(detector.on_key_down(27, 1));
    CHECK(!detector.on_key_down(27, 2));
    CHECK(!detector.on_key_down(65, 2.1));
    CHECK(!detector.on_key_down(27, 2.2));
    CHECK(detector.on_key_down(27, 2.6));
    CHECK(!detector.on_key_down(27, 3));
    CHECK(!detector.on_key_down(27, 2));
    CHECK(detector.on_key_down(27, 2));
    CHECK(!detector.on_key_down(13, 4));
    CHECK(!detector.on_key_down(27, 5));
    CHECK(detector.on_key_down(27, 5.3999));
    CHECK(!detector.on_key_down(27, 5.4));
    CHECK(!detector.on_key_down(27, 5.8001));
    CHECK(detector.on_key_down(27, 5.9));
}

void parsing() {
    Command c = command(R"({"type":"show","display":{"x":-1920,"y":0,"w":1920,"h":1080},"window":null,"target":{"x":1,"y":2,"w":3,"h":4},"cursor":{"x":-5,"y":6},"click_ripple":true,"gaze":{"x":7,"y":8},"phase":"skill_replay","label":"a\n\"b\"","elapsed_ms":12})");
    CHECK(c.kind == Kind::Show && c.display.x == -1920 && !c.has_window && c.has_target && c.target.h == 4);
    CHECK(c.has_cursor && c.cursor.x == -5 && c.click_ripple && c.has_gaze && c.phase == Phase::SkillReplay);
    CHECK(c.label == "a\n\"b\"" && c.elapsed_ms == 12);
    c = command(R"({"type":"summon"})");
    CHECK(c.kind == Kind::Summon && !c.has_display && !c.has_at);
    c = command(R"({"type":"summon","display":{"x":0,"y":0,"w":100,"h":100},"at":{"x":3,"y":4}})" "\r");
    CHECK(c.has_display && c.has_at && c.at.y == 4);
    CHECK(command(R"({"type":"dismiss"})").kind == Kind::Dismiss);
    CHECK(command(R"({"type":"hide"})").kind == Kind::Hide);
    CHECK(command(R"({"type":"quit"})").kind == Kind::Quit);
    c = command(R"({"type":"voice_state","state":"speaking","audio_level":60})");
    CHECK(c.voice == Voice::Speaking && c.has_level && std::fabs(c.level - 0.6) < 1e-9);
    CHECK(command(R"({"type":"voice_state","state":"speaking","audio_level":100})").level == 1);
    CHECK(command(R"({"type":"voice_state","state":"speaking","audio_level":250})").level == 1);
    CHECK(command(R"({"type":"voice_state","state":"speaking","audio_level":0.25})").level == 0.25);
    CHECK(command(R"({"type":"voice_state","state":"speaking","audio_level":0})").level == 0);
    CHECK(command(R"({"type":"voice_state","state":"muted"})").voice == Voice::Muted);
    c = command(R"({"type":"voice_state","state":"listening","audio_level":-3})");
    CHECK(c.voice == Voice::Listening && c.level == 0);
    CHECK(!command(R"({"type":"voice_state","state":"idle"})").has_level);
    c = command(R"({"type":"guide","display":{"x":0,"y":0,"w":100,"h":100},"step":{"index":1,"total":2,"rect":{"x":10,"y":20,"w":30,"h":40},"title":"\uacf5\uc720","hint":"","advance_on":"click_in_rect"}})");
    CHECK(c.kind == Kind::Guide && c.step.total == 2 && c.step.rect.w == 30 && c.step.title == "공유" && c.step.advance_on == Advance::ClickInRect);

    Command junk;
    for (const char* bad : {"", "nope", "{}", "[]", "{\"type\":\"summon_kiwi\"}", "{\"type\":\"SummonKiwi\"}",
                            "{\"type\":\"voice_state\",\"state\":\"dancing\"}",
                            "{\"type\":\"voice_state\",\"state\":\"speaking\",\"audio_level\":1e999}",
                            "{\"type\":\"show\",\"phase\":\"done\",\"label\":\"\"}",
                            "{\"type\":\"summon\",\"at\":{\"x\":1.5,\"y\":0}}",
                            "{\"type\":\"summon\",\"at\":{\"x\":9999999999,\"y\":0}}",
                            "{\"type\":\"guide\",\"display\":{\"x\":0,\"y\":0,\"w\":-1,\"h\":1}}",
                            "{\"type\":\"hide\"}x", "{\"type\":\"hide\",\"type\":\"quit\"}", "\xff\xfe"})
        CHECK(!parse_command(bad, junk));
    CHECK(!parse_command(std::string(5000, '['), junk));
}

void queueing() {
    CommandQueue q;
    q.push(command(R"({"type":"summon"})"));
    for (int i = 0; i < 1000; ++i)
        q.push(command("{\"type\":\"voice_state\",\"state\":\"speaking\",\"audio_level\":0." + std::to_string(i % 9 + 1) + "}"));
    CHECK(q.size() == 2);
    q.push(command(R"({"type":"dismiss"})"));
    CHECK(q.size() == 1);
    q.push(command(R"({"type":"voice_state","state":"idle"})"));
    Command c;
    CHECK(q.pop(c) && c.kind == Kind::Dismiss);
    CHECK(q.pop(c) && c.kind == Kind::VoiceState);
    CHECK(!q.pop(c));

    CommandQueue full;
    full.push(command(R"({"type":"dismiss"})"));
    for (int i = 0; i < 600; ++i) {
        full.push(command(R"({"type":"summon"})"));
        full.push(command(R"({"type":"voice_state","state":"listening"})"));
    }
    CHECK(full.size() == CommandQueue::kCapacity);
    CHECK(full.pop(c) && c.kind == Kind::Dismiss);
    full.push(command(R"({"type":"quit"})"));
    full.push(command(R"({"type":"summon"})"));
    CHECK(full.size() == 1 && full.pop(c) && c.kind == Kind::Quit);

    CommandQueue shows;
    const std::string show = R"({"type":"show","display":{"x":0,"y":0,"w":100,"h":100},"cursor":{"x":1,"y":1},"phase":"acting","label":"")";
    shows.push(command(show + ",\"click_ripple\":true}"));
    shows.push(command(show + "}"));
    shows.push(command(show + "}"));
    CHECK(shows.size() == 2);
}

void summoning() {
    Desk desk;
    Overlay o;
    o.apply(command(R"({"type":"summon"})"), desk, 1);
    CHECK(o.visible && o.display.area.x == 0);
    const Area body = kStarBody.moved(o.tip(10));
    CHECK(Area({0, 0, 1280, 800}).grown(-8).contains(body));
    const Vec2 first = o.tip(10);
    desk.cursor = {100, 100};
    o.apply(command(R"({"type":"summon"})"), desk, 11);
    CHECK(o.tip(12).x == first.x && o.tip(12).y == first.y);
    o.apply(command(R"({"type":"summon","at":{"x":200,"y":300}})"), desk, 13);
    CHECK(o.tip(13).x == first.x);
    CHECK(o.tip(14).x == 200 && o.tip(14).y == 300);
    o.apply(command(R"({"type":"summon","at":{"x":-600,"y":300}})"), desk, 15);
    CHECK(o.display.area.x == -1280 && o.tip(15).x == -600);
    o.apply(command(R"({"type":"show","display":{"x":0,"y":0,"w":1280,"h":800},"phase":"observing","label":""})"), desk, 16);
    CHECK(o.visible);
    o.apply(command(R"({"type":"dismiss"})"), desk, 17);
    CHECK(!o.visible && o.fading && o.opacity(17) == 1 && o.wake(17.01) == kFastFrame);
    CHECK(o.wake(18) == kNeverWake && o.opacity(18) == 0);
    o.apply(command(R"({"type":"summon"})"), desk, 19);
    CHECK(o.tip(19).x == 126 && o.tip(19).y == 122);
    o.apply(command(R"({"type":"hide"})"), desk, 20);
    CHECK(!o.visible && !o.fading && o.wake(20) == kNeverWake);
    o.apply(command(R"({"type":"quit"})"), desk, 21);
    CHECK(o.quit);
}

void showing() {
    Desk desk;
    Overlay o;
    const std::string head = R"({"type":"show","display":{"x":0,"y":0,"w":1280,"h":800},"label":"")";
    o.apply(command(head + R"(,"cursor":{"x":50,"y":60},"click_ripple":true,"phase":"error"})"), desk, 1);
    CHECK(o.visible && o.tip(2).x == 50 && o.rippling(1.1) && o.ripple.color == kCoral && !o.rippling(2));
    o.apply(command(head + R"(,"phase":"observing"})"), desk, 3);
    CHECK(o.visible && o.phase == Phase::Observing && o.tip(4).x == 50 && o.tip(4).y == 60);
    o.apply(command(head + R"(,"target":{"x":100,"y":200,"w":40,"h":20},"click_ripple":true,"phase":"acting"})"), desk, 5);
    CHECK(o.visible && o.tip(6).x == 120 && o.tip(6).y == 210 && o.ripple.center.x == 120 && o.ripple.center.y == 210);
    o.apply(command(head + R"(,"cursor":{"x":7,"y":8},"target":{"x":100,"y":200,"w":40,"h":20},"phase":"acting"})"), desk, 7);
    CHECK(o.tip(8).x == 7 && o.tip(8).y == 8);

    Overlay fresh;
    fresh.apply(command(head + R"(,"target":{"x":100,"y":200,"w":40,"h":20},"phase":"acting"})"), desk, 1);
    CHECK(fresh.visible && fresh.tip(1).x == 120 && fresh.tip(1).y == 210);
    Overlay bare;
    desk.cursor = {300, 400};
    bare.apply(command(head + R"(,"phase":"thinking"})"), desk, 1);
    CHECK(bare.visible && bare.tip(1).x == 300 && bare.tip(1).y == 400);
    Overlay moved;
    desk.cursor = {-600, 400};
    moved.apply(command(head + R"(,"phase":"thinking"})"), desk, 1);
    CHECK(moved.visible && moved.display.area.x == 0 && moved.display.area.contains(kStarBody.moved(moved.tip(1))));
}

void voices() {
    Desk desk;
    Overlay o;
    const Command speak = command(R"({"type":"voice_state","state":"speaking","audio_level":0.5})");
    const Command summon = command(R"({"type":"summon"})");
    o.apply(speak, desk, 1);
    CHECK(!o.visible && o.wake(1) == kNeverWake);
    o.apply(summon, desk, 2.5);
    CHECK(o.voice == Voice::Speaking && o.level == 0.5);
    CHECK(o.wake(100) == kVoiceFrame);
    o.apply(command(R"({"type":"hide"})"), desk, 101);
    CHECK(o.voice == Voice::Idle);
    o.apply(speak, desk, 102);
    o.apply(summon, desk, 102 + kVoiceHold + 0.5);
    CHECK(o.voice == Voice::Idle);
}

void sleeping() {
    Desk desk;
    Overlay o;
    CHECK(o.wake(0) == kNeverWake);
    o.apply(command(R"({"type":"summon"})"), desk, 10);
    CHECK(o.wake(10.05) == kFastFrame);
    CHECK(o.wake(11) == kCalmFrame);
    CHECK(o.wake(13.99) > 0 && o.wake(13.99) < kCalmFrame);
    CHECK(o.wake(10 + kRestAfter) == kNeverWake);
    o.apply(command(R"({"type":"voice_state","state":"idle"})"), desk, 20);
    CHECK(o.wake(21) == kCalmFrame && o.wake(25) == kNeverWake);
    o.apply(command(R"({"type":"voice_state","state":"muted"})"), desk, 30);
    CHECK(o.voice == Voice::Muted && o.wake(35) == kNeverWake);
}

void guiding() {
    GuideStep step = command(R"({"type":"guide","display":{"x":0,"y":0,"w":1,"h":1},"step":{"index":0,"total":3,"rect":{"x":0,"y":0,"w":1,"h":1},"title":"공유 버튼을 눌러 주세요","hint":"오른쪽 위에 있는 파란색 버튼이에요. 누르면 함께 볼 사람을 고를 수 있어요.","advance_on":"click_in_rect"}})").step;
    for (const double unit : {1.0, 1.5}) {
        const Display display{{-1920, 0, 1920, 1080}, unit};
        for (const auto& size : {std::pair<std::uint32_t, std::uint32_t>{24, 24}, {160, 36}, {700, 420}, {1300, 60}})
            for (const int x : {-1920, -1500, -960, -400, -30})
                for (const int y : {0, 200, 540, 900, 1050}) {
                    step.rect = {x, y, size.first, size.second};
                    const Layout l = lay_out(display, step, ruler);
                    const Area target = step.rect.area().clipped(display.area);
                    const Area card{l.card_at.x, l.card_at.y, l.card.size.x * unit, l.card.size.y * unit};
                    CHECK(!l.card.empty() && display.area.contains(card));
                    CHECK(card.shared(target) == 0 && card.shared(kStarBody.scaled(unit).moved(l.tip)) == 0);
                    CHECK(target.grown(8 * unit).contains({l.tip.x, l.tip.y, 0, 0}));
                }
    }
    step.rect = {0, 0, 1920, 1080};
    CHECK(!lay_out({{0, 0, 1920, 1080}, 1}, step, ruler).has_halo);
    step.rect = {5000, 5000, 10, 10};
    CHECK(!lay_out({{0, 0, 1920, 1080}, 1}, step, ruler).has_halo);

    Desk desk;
    Overlay o;
    Command c;
    c.kind = Kind::Guide;
    c.has_display = true;
    c.display = {0, 0, 1280, 800};
    c.step = step;
    c.step.rect = {100, 100, 80, 30};
    o.apply(c, desk, 1);
    CHECK(o.visible && o.guided && o.guide.has_halo && o.guide.card.progress.text == "1/3" && o.wake(50) == kCalmFrame);
    o.apply(command(R"({"type":"summon"})"), desk, 51);
    CHECK(!o.guided && o.visible);
    const auto numbered = [&step](std::uint32_t index, std::uint32_t total) {
        step.index = index;
        step.total = total;
        return make_card(step, {600, 400}, ruler).progress.text;
    };
    CHECK(numbered(2, 3) == "3/3" && numbered(3, 3).empty() && numbered(0, 1).empty());
}

void wrapping() {
    const std::string korean = "오른쪽 위에 있는 파란색 버튼이에요 누르면 함께 볼 사람을 고를 수 있어요";
    const auto rows = wrap(korean, Font::Hint, 140, 20, ruler);
    std::string joined;
    for (const auto& row : rows) {
        CHECK(row.width <= 140);
        joined += (joined.empty() ? "" : " ") + row.text;
    }
    CHECK(rows.size() > 1 && joined == korean);
    const auto cut = wrap(korean, Font::Hint, 140, 2, ruler);
    CHECK(cut.size() == 2 && cut[1].width <= 140 && cut[1].text.find("\xE2\x80\xA6") != std::string::npos);
    const auto solid = wrap(std::string(100, 'w'), Font::Hint, 70, 30, ruler);
    CHECK(solid.size() > 1 && solid[0].width <= 70);
    CHECK(wrap("  \n\t ", Font::Hint, 70, 3, ruler).empty());
}

void geometry() {
    const Star star = star_outline();
    Vec2 points[] = {star.start, star.curves[0].end, star.curves[1].end, star.curves[2].end};
    for (const Vec2 p : points) {
        CHECK(std::fabs(std::hypot(p.x - kStarCenter.x, p.y - kStarCenter.y) - std::hypot(16.0, 16.0)) < 1e-9);
        CHECK(kStarBody.contains({p.x, p.y, 0, 0}));
    }
    CHECK(star.start.x == 0 && star.start.y == 0);
    CHECK(star.curves[3].end.x == star.start.x && star.curves[3].end.y == star.start.y);
    for (const Curve& curve : star.curves)
        CHECK(std::hypot(curve.control.x - kStarCenter.x, curve.control.y - kStarCenter.y) < 8);
}

void bridge() {
    const std::string o = "http://127.0.0.1:4317";
    CHECK(same_origin(o + "/", o) && same_origin(o + "/a?b", o));
    for (const char* bad : {"http://127.0.0.1:43170/", "http://127.0.0.1:4317@evil.example/", "http://127.0.0.1:4317.evil.example/", "about:blank", ""})
        CHECK(!same_origin(bad, o));
    for (const char* good : {"http://127.0.0.1", "http://127.0.0.1:4317/", "http://localhost:9000/hud?x=1&y=2", "http://localhost/#a",
                             "http://[::1]:4317/", "http://[::1]", "http://127.0.0.1:65535?q"})
        CHECK(is_loopback_url(good));
    for (const char* bad : {"", "https://127.0.0.1/", "http://127.0.0.1.evil.example/", "http://127.0.0.1:4317@evil.example/",
                            "http://127.0.0.1@evil.example/", "http://localhost.evil.example", "http://evil.example/127.0.0.1",
                            "http://127.0.0.1:/", "http://127.0.0.1:0/", "http://127.0.0.1:65536/", "http://127.0.0.1:043/",
                            "http://127.0.0.1:123456/", "http://127.0.0.1\\@evil.example/", "http://127.0.0.1/ x", "http://127.0.0.1/'",
                            "http://127.0.0.1/<b>", "file:///C:/x", "http://[::2]/"})
        CHECK(!is_loopback_url(bad));
    CHECK(origin_of("http://127.0.0.1:4317/a?b") == "http://127.0.0.1:4317" && origin_of("http://[::1]:9/") == "http://[::1]:9");
    CHECK(origin_of("http://localhost?q") == "http://localhost" && origin_of("http://localhost:80/") == "http://localhost");
    CHECK(origin_of("http://localhost:8080") == "http://localhost:8080" && origin_of("nope").empty());
    for (const int extent : {1280, 1920, 5760})
        for (const int pixel : {0, 1, extent / 3, extent - 1})
            CHECK(static_cast<long long>(absolute_coordinate(pixel - 1280, -1280, extent)) * extent / 65536 == pixel);
    Chord chord;
    CHECK(parse_chord("Ctrl+Shift+V", chord) && chord.modifiers.size() == 2 && chord.key == 'V');
    CHECK(parse_chord("enter", chord) && chord.key == 0x0D);
    for (const char* bad : {"", "ctrl", "ctrl+", "hyper+a", "ab"}) CHECK(!parse_chord(bad, chord));
    CHECK(quote_json("a\"\n<") == "\"a\\\"\\u000a\\u003c\"");
}

void requests() {
    for (const char* good : {"/api/", "/api/state", "/api/chat", "/api/attachments?name=a%20b.png&x=1", "/api/a.b/c~d"})
        CHECK(is_valid_constellation_path(good));
    for (const char* bad : {"", "/", "/api", "api/state", "/API/state", " /api/state", "/v1/api/", "http://127.0.0.1/api/", "/api/../etc",
                            "/api/a..b", "/api/..", "/api/a b", "/api/a\tb", "/api/a\r\nHost: x", "/api/a\x01", "/api/a\x7F",
                            "/api/\xED\x82\xA4", "/api/a#b", "/api/a\\b"})
        CHECK(!is_valid_constellation_path(bad));
    CHECK(!is_valid_constellation_path(std::string("/api/a\0b", 8)));

    std::string method;
    CHECK(normalize_http_method("", method) && method == "GET");
    const std::pair<const char*, const char*> methods[] = {{"GET", "GET"}, {"get", "GET"}, {"Post", "POST"}, {"put", "PUT"},
                                                           {"pAtCh", "PATCH"}, {"delete", "DELETE"}, {"head", "HEAD"}};
    for (const auto& m : methods) CHECK(normalize_http_method(m.first, method) && method == m.second);
    for (const char* bad : {" ", "GET ", " GET", "OPTIONS", "TRACE", "CONNECT", "GE", "GETS", "POST\r\n", "G\xC3\x89T"})
        CHECK(!normalize_http_method(bad, method));
    CHECK(!normalize_http_method(std::string("GET\0", 4), method));

    CHECK(parse_port_or_default("4207", 1) == 4207 && parse_port_or_default("1") == 1 && parse_port_or_default("65535") == 65535);
    CHECK(parse_port_or_default("") == 4207 && parse_port_or_default("", 9) == 9);
    for (const char* bad : {"0", "65536", "99999", "04207", "abc", "42a7", "-1", "+80", " 4207", "4207 ", "4207.0", "100000", "4294971503",
                            "99999999999999999999"})
        CHECK(parse_port_or_default(bad) == 4207 && parse_port_or_default(bad, 7) == 7);

    CHECK(percent_encode_component("").empty() && percent_encode_component("AZaz09") == "AZaz09");
    CHECK(percent_encode_component("region-1.png") == "region%2D1%2Epng");
    CHECK(percent_encode_component(" /?&=%#+_~") == "%20%2F%3F%26%3D%25%23%2B%5F%7E");
    CHECK(percent_encode_component("\xED\x82\xA4\xEC\x9C\x84.png") == "%ED%82%A4%EC%9C%84%2Epng");
    CHECK(percent_encode_component("\xF0\x9F\x8C\x9F") == "%F0%9F%8C%9F");
    CHECK(percent_encode_component(std::string("a\0\n", 3)) == "a%00%0A");
}

void origins() {
    struct Case {
        const char* origin;
        const char* host;
        std::uint16_t port;
    };
    const Case cases[] = {{"http://127.0.0.1:4317", "127.0.0.1", 4317}, {"http://127.0.0.1", "127.0.0.1", 80},
                          {"http://localhost", "localhost", 80},        {"http://localhost:65535", "localhost", 65535},
                          {"http://localhost:80", "localhost", 80},     {"http://[::1]:4317", "::1", 4317},
                          {"http://[::1]", "::1", 80},                  {"http://[::1]:1", "::1", 1}};
    for (const Case& c : cases) {
        std::string host;
        std::uint16_t port = 0;
        CHECK(parse_loopback_host_port(c.origin, host, port) && host == c.host && port == c.port);
    }
    std::string host;
    std::uint16_t port = 0;
    for (const char* bad : {"", "127.0.0.1:4317", "https://127.0.0.1", "http://", "http://evil.example", "http://127.0.0.1.evil.example",
                            "http://127.0.0.2", "http://0.0.0.0:4317", "http://[::2]:1", "http://[::1", "http://::1", "http://[::1]4317",
                            "http://127.0.0.1:", "http://127.0.0.1:0", "http://127.0.0.1:65536", "http://127.0.0.1:04317",
                            "http://127.0.0.1:abc", "http://127.0.0.1:4317/", "http://localhost/a", "http://localhost?q", "http://localhost#a",
                            "http://localhost@evil.example", "http://localhost:1@evil.example", "http://local host"})
        CHECK(!parse_loopback_host_port(bad, host, port));
}

void replies() {
    const std::string head = "window.__starfallBridgeReply && window.__starfallBridgeReply(";
    CHECK(bridge_reply_script(7, true, 200, "{\"ok\":true}") == head + "7,true,200,\"{\\\"ok\\\":true}\")");
    CHECK(bridge_reply_script(1, false, 0, "{}") == head + "1,false,0,\"{}\")");
    CHECK(bridge_reply_script(9007199254740991LL, false, 503, "") == head + "9007199254740991,false,503,\"\")");
    CHECK(bridge_reply_script(-1, true, 204, "\\\n</script>") == head + "-1,true,204,\"\\\\\\u000a\\u003c/script>\")");
    CHECK(bridge_reply_script(2, true, 200, "\xED\x82\xA4") == head + "2,true,200,\"\xED\x82\xA4\")");
    CHECK(visible_script(true) == "window.__starfallVisible && window.__starfallVisible(true)");
    CHECK(visible_script(false) == "window.__starfallVisible && window.__starfallVisible(false)");
    CHECK(is_utf8("") && is_utf8("a\xED\x82\xA4\xF0\x9F\x8C\x9F"));
    for (const char* bad : {"\xFF", "a\x80", "\xED\x82", "\xC0\x80", "\xED\xA0\x80"}) CHECK(!is_utf8(bad));
}

void picking() {
    PickedTarget t;
    CHECK(parse_cursor_target(R"({"app_name":"A\"","window_id":42,"window_title":"W","title":"T","role":"button","bounds":{"x":-5,"y":6,"w":70,"h":80},"secure":false})", t));
    CHECK(t.app_name == "A\"" && t.window_id == 42 && t.window_title == "W" && t.title == "T" && t.role == "button");
    CHECK(t.x == -5 && t.y == 6 && t.w == 70 && t.h == 80);
    t.observed_at_ms = 1700000000123LL;
    const std::string one = R"({"kind":"element","app_name":"A\"","window_id":42,"window_title":"W","title":"T","role":"button","bounds":{"x":-5,"y":6,"w":70,"h":80},"observed_at_ms":1700000000123})";
    CHECK(picked_targets_json({}) == "[]" && picked_targets_json({t}) == "[" + one + "]");
    CHECK(picked_targets_json({t, t}) == "[" + one + "," + one + "]");
    CHECK(matches_picked_target({t}, {-5, 6, 70, 80}) && !matches_picked_target({}, {-5, 6, 70, 80}));
    for (const Rect& r : {Rect{-4, 6, 70, 80}, Rect{-5, 7, 70, 80}, Rect{-5, 6, 71, 80}, Rect{-5, 6, 70, 81}})
        CHECK(!matches_picked_target({t}, r));
    CHECK(parse_cursor_target(R"({"context":{"bounds":{"x":1,"y":2,"w":3,"h":4}}})", t) && t.x == 1 && t.h == 4);
    CHECK(t.app_name.empty() && t.window_id == 0 && t.observed_at_ms == 0);
    CHECK(parse_cursor_target(R"({"context":null,"bounds":{"x":9,"y":2,"w":3,"h":4},"secure":null})", t) && t.x == 9);
    for (const char* bad : {"", "[]", "null", "{}", R"({"bounds":null})", R"({"bounds":{"x":1,"y":2,"w":0,"h":4}})",
                            R"({"bounds":{"x":1,"y":2,"w":3,"h":0}})", R"({"bounds":{"x":1,"y":2,"w":-3,"h":4}})",
                            R"({"bounds":{"x":1.5,"y":2,"w":3,"h":4}})", R"({"bounds":{"x":"1","y":2,"w":3,"h":4}})",
                            R"({"bounds":{"x":1,"y":2,"w":3}})", R"({"bounds":{"x":1,"y":2,"w":3,"h":4},"secure":true})",
                            R"({"bounds":{"x":1,"y":2,"w":3,"h":4},"secure":1})",
                            R"({"context":{"secure":true,"bounds":{"x":1,"y":2,"w":3,"h":4}}})",
                            R"({"context":{},"bounds":{"x":1,"y":2,"w":3,"h":4}})"})
        CHECK(!parse_cursor_target(bad, t));
    CHECK(t.x == 9);
}

}

int main() {
    annotations();
    double_escape();
    parsing();
    queueing();
    summoning();
    showing();
    voices();
    sleeping();
    guiding();
    wrapping();
    geometry();
    bridge();
    requests();
    origins();
    replies();
    picking();
    std::printf("%d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}
