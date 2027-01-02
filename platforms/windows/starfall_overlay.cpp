#include <windows.h>
#include <objidl.h>
#include <shellscalingapi.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
namespace Gdiplus {
using std::max;
using std::min;
}
#include <gdiplus.h>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>
#include <unordered_map>
#include <vector>
#include "overlay_core.h"
#include "win_util.h"

#ifndef CREATE_WAITABLE_TIMER_HIGH_RESOLUTION
#define CREATE_WAITABLE_TIMER_HIGH_RESOLUTION 0x00000002
#endif
#ifndef WDA_EXCLUDEFROMCAPTURE
#define WDA_EXCLUDEFROMCAPTURE 0x00000011
#endif

namespace {

using namespace sfo;

constexpr wchar_t kClass[] = L"StarfallOverlay";
constexpr double kPi = 3.14159265358979323846;
constexpr std::size_t kLongestLine = 1u << 20;

double seconds() {
    LARGE_INTEGER count, rate;
    QueryPerformanceCounter(&count);
    QueryPerformanceFrequency(&rate);
    return static_cast<double>(count.QuadPart) / static_cast<double>(rate.QuadPart);
}

Gdiplus::Color color(std::uint32_t rgb, double alpha = 1) {
    const auto a = static_cast<BYTE>(std::lround(std::min(std::max(alpha, 0.0), 1.0) * 255));
    return Gdiplus::Color(a, (rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255);
}

Gdiplus::RectF rectf(const Area& a) {
    return Gdiplus::RectF(float(a.x), float(a.y), float(a.w), float(a.h));
}

void rounded_path(Gdiplus::GraphicsPath& path, const Area& a, double radius) {
    const float d = float(std::min(radius * 2, std::min(a.w, a.h)));
    if (d <= 0) {
        path.AddRectangle(rectf(a));
        return;
    }
    const float l = float(a.x), t = float(a.y), r = float(a.right()) - d, b = float(a.bottom()) - d;
    path.AddArc(l, t, d, d, 180, 90);
    path.AddArc(r, t, d, d, 270, 90);
    path.AddArc(r, b, d, d, 0, 90);
    path.AddArc(l, b, d, d, 90, 90);
    path.CloseFigure();
}

void star_path(Gdiplus::GraphicsPath& path) {
    const Star star = star_outline();
    Vec2 from = star.start;
    for (const Curve& curve : star.curves) {
        const Vec2 a = from + (curve.control - from) * (2.0 / 3);
        const Vec2 b = curve.end + (curve.control - curve.end) * (2.0 / 3);
        path.AddBezier(float(from.x), float(from.y), float(a.x), float(a.y), float(b.x), float(b.y),
                       float(curve.end.x), float(curve.end.y));
        from = curve.end;
    }
    path.CloseFigure();
}

class Typeface {
public:
    Typeface() : format(Gdiplus::StringFormat::GenericTypographic()->Clone()) {
        for (const wchar_t* name : {L"Malgun Gothic", L"Segoe UI"}) {
            family.reset(new Gdiplus::FontFamily(name));
            if (family->IsAvailable()) break;
            family.reset();
        }
        if (!family) family.reset(Gdiplus::FontFamily::GenericSansSerif()->Clone());
        format->SetFormatFlags(format->GetFormatFlags() | Gdiplus::StringFormatFlagsMeasureTrailingSpaces |
                               Gdiplus::StringFormatFlagsNoWrap | Gdiplus::StringFormatFlagsNoClip);
        fonts[0].reset(new Gdiplus::Font(family.get(), 15, Gdiplus::FontStyleBold, Gdiplus::UnitPixel));
        fonts[1].reset(new Gdiplus::Font(family.get(), 14, Gdiplus::FontStyleRegular, Gdiplus::UnitPixel));
        fonts[2].reset(new Gdiplus::Font(family.get(), 12, Gdiplus::FontStyleRegular, Gdiplus::UnitPixel));
        scratch_bitmap.reset(new Gdiplus::Bitmap(1, 1, PixelFormat32bppPARGB));
        scratch_graphics.reset(new Gdiplus::Graphics(scratch_bitmap.get()));
        scratch_graphics->SetTextRenderingHint(Gdiplus::TextRenderingHintAntiAlias);
    }
    const Gdiplus::Font* font(Font f) const { return fonts[static_cast<int>(f)].get(); }
    double width(const std::string& text, Font f) {
        if (text.empty()) return 0;
        auto& cache = widths[static_cast<int>(f)];
        const auto found = cache.find(text);
        if (found != cache.end()) return found->second;
        const std::wstring wide = sfw::widen(text);
        Gdiplus::RectF box;
        scratch_graphics->MeasureString(wide.c_str(), static_cast<int>(wide.size()), font(f), Gdiplus::PointF(0, 0),
                                        format.get(), &box);
        if (cache.size() >= kWidthCacheLimit) cache.clear();
        cache.emplace(text, box.Width);
        return box.Width;
    }
    void write(Gdiplus::Graphics& g, const Line& line, double x, double y, Font f, std::uint32_t rgb) const {
        const std::wstring wide = sfw::widen(line.text);
        Gdiplus::SolidBrush brush(color(rgb));
        g.DrawString(wide.c_str(), static_cast<int>(wide.size()), font(f), Gdiplus::PointF(float(x), float(y)), format.get(), &brush);
    }

private:
    static constexpr std::size_t kWidthCacheLimit = 4096;
    std::unique_ptr<Gdiplus::FontFamily> family;
    std::unique_ptr<Gdiplus::StringFormat> format;
    std::unique_ptr<Gdiplus::Font> fonts[3];
    std::unique_ptr<Gdiplus::Bitmap> scratch_bitmap;
    std::unique_ptr<Gdiplus::Graphics> scratch_graphics;
    std::unordered_map<std::string, double> widths[3];
};

class Surface {
public:
    Surface() = default;
    Surface(const Surface&) = delete;
    Surface& operator=(const Surface&) = delete;
    ~Surface() { release(); }

    HDC dc = nullptr;
    SIZE size{0, 0};
    std::uint32_t* bits = nullptr;

    template <class Paint>
    bool draw(const Area& bounds, Paint paint) {
        if (!resize(static_cast<int>(std::ceil(bounds.w)), static_cast<int>(std::ceil(bounds.h)))) return false;
        GdiFlush();
        std::memset(bits, 0, static_cast<std::size_t>(size.cx) * static_cast<std::size_t>(size.cy) * 4);
        Gdiplus::Bitmap target(size.cx, size.cy, size.cx * 4, PixelFormat32bppPARGB, reinterpret_cast<BYTE*>(bits));
        Gdiplus::Graphics g(&target);
        g.SetSmoothingMode(Gdiplus::SmoothingModeAntiAlias);
        g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHalf);
        g.SetTextRenderingHint(Gdiplus::TextRenderingHintAntiAlias);
        g.TranslateTransform(float(-bounds.x), float(-bounds.y));
        paint(g);
        g.Flush(Gdiplus::FlushIntentionSync);
        return g.GetLastStatus() == Gdiplus::Ok;
    }

private:
    HBITMAP bitmap = nullptr;
    HGDIOBJ previous = nullptr;

    void release() {
        if (dc) {
            SelectObject(dc, previous);
            DeleteDC(dc);
        }
        if (bitmap) DeleteObject(bitmap);
        dc = nullptr;
        bitmap = nullptr;
        bits = nullptr;
        size = {0, 0};
    }
    bool resize(int w, int h) {
        if (w <= 0 || h <= 0 || w > 16384 || h > 16384) return false;
        if (bitmap && size.cx == w && size.cy == h) return true;
        release();
        BITMAPINFO info{};
        info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        void* memory = nullptr;
        bitmap = CreateDIBSection(nullptr, &info, DIB_RGB_COLORS, &memory, nullptr, 0);
        if (!bitmap) return false;
        dc = CreateCompatibleDC(nullptr);
        if (!dc) {
            release();
            return false;
        }
        previous = SelectObject(dc, bitmap);
        bits = static_cast<std::uint32_t*>(memory);
        size = {w, h};
        return true;
    }
};

struct Look {
    Phase phase;
    Voice voice;
    double level;
    double scale;
    double time;
    bool guided;
};

void paint_ring(Gdiplus::Graphics& g, Vec2 center, double radius, double width, std::uint32_t rgb, double alpha) {
    Gdiplus::Pen pen(color(rgb, alpha), float(width));
    g.DrawEllipse(&pen, float(center.x - radius), float(center.y - radius), float(radius * 2), float(radius * 2));
}

void paint_star(Gdiplus::Graphics& g, Vec2 tip, const Look& look, double unit) {
    const Vec2 center = tip + kStarCenter * unit;
    const double breath = std::sin(look.time * kPi * 2 / 2.4);
    const bool working = look.phase == Phase::Thinking || look.phase == Phase::Acting || look.phase == Phase::SkillReplay;
    if (sfo::lively(look.voice) && !(look.voice == Voice::Guiding && look.guided)) {
        const double reach = (34 + 2 * breath + 10 * look.level) * unit;
        Gdiplus::SolidBrush glow(color(kPeriwinkle, 0.035));
        for (int i = 8; i > 0; --i) {
            const float r = float(reach * i / 8);
            g.FillEllipse(&glow, float(center.x) - r, float(center.y) - r, r * 2, r * 2);
        }
    }
    if (look.voice == Voice::Listening)
        paint_ring(g, center, 27 * (1 + 0.04 * breath + 0.3 * look.level) * unit, 2.5 * unit, kPeriwinkleDeep, 0.9);
    if (look.voice == Voice::Speaking)
        for (int i = 0; i < 2; ++i) {
            const double k = std::fmod(look.time / 1.4 + i * 0.5, 1.0);
            paint_ring(g, center, 27 * (0.9 + (0.4 + 0.45 * look.level) * k) * unit, 2 * unit, kPeriwinkle,
                       std::sin(k * kPi) * (0.5 + 0.4 * look.level));
        }
    if (look.voice == Voice::Thinking || working) {
        paint_ring(g, center, 27 * unit, 2.5 * unit, kPeriwinkle, 0.35);
        Gdiplus::Pen arc(color(kPeriwinkleDeep), float(3.5 * unit));
        arc.SetStartCap(Gdiplus::LineCapRound);
        arc.SetEndCap(Gdiplus::LineCapRound);
        const float r = float(27 * unit);
        g.DrawArc(&arc, float(center.x) - r, float(center.y) - r, r * 2, r * 2, float(std::fmod(look.time / 1.3, 1.0) * 360), 108.0f);
    }

    const bool alarmed = look.phase == Phase::Confirming || look.phase == Phase::Error;
    const Gdiplus::GraphicsState state = g.Save();
    g.TranslateTransform(float(tip.x), float(tip.y));
    g.ScaleTransform(float(look.scale), float(look.scale));
    Gdiplus::GraphicsPath path;
    star_path(path);
    g.TranslateTransform(1.0f, 2.5f);
    Gdiplus::SolidBrush shadow(color(0x141622, 0.28));
    g.FillPath(&shadow, &path);
    g.TranslateTransform(-1.0f, -2.5f);
    Gdiplus::Pen edge(color(0xffffff), 4.0f);
    edge.SetLineJoin(Gdiplus::LineJoinRound);
    g.DrawPath(&edge, &path);
    Gdiplus::SolidBrush body(color(alarmed ? kCoral : look.phase == Phase::Done ? kSage : kPeriwinkle));
    g.FillPath(&body, &path);
    Gdiplus::Pen rim(color(alarmed ? kCoral : kPeriwinkleDeep), 1.4f);
    rim.SetLineJoin(Gdiplus::LineJoinRound);
    g.DrawPath(&rim, &path);
    g.Restore(state);
}

void paint_card(Gdiplus::Graphics& g, const Card& card, Vec2 at, double unit, const Typeface& face) {
    const Gdiplus::GraphicsState state = g.Save();
    g.TranslateTransform(float(at.x), float(at.y));
    g.ScaleTransform(float(unit), float(unit));
    const Area area{0, 0, card.size.x, card.size.y};
    for (int i = 0; i < 10; ++i) {
        const double spread = 10 - i;
        Gdiplus::GraphicsPath cast;
        rounded_path(cast, area.moved({0, 3}).grown(spread), 14 + spread);
        Gdiplus::SolidBrush shade(color(0x1b1838, 0.004 * (i + 1)));
        g.FillPath(&shade, &cast);
    }
    Gdiplus::GraphicsPath sheet;
    rounded_path(sheet, area, 14);
    Gdiplus::SolidBrush paper(color(0xffffff));
    g.FillPath(&paper, &sheet);
    Gdiplus::Pen border(color(kPeriwinkleDeep, 0.35), 1);
    g.DrawPath(&border, &sheet);
    double y = kCardPadY + 2;
    if (!card.progress.text.empty())
        face.write(g, card.progress, std::floor(card.size.x - kCardPadX - card.progress.width), y + 2, Font::Progress, kPeriwinkleDeep);
    for (const auto& line : card.title) {
        face.write(g, line, kCardPadX, y, card.title_font, 0x1b1838);
        y += kCardLine;
    }
    y += kCardTitleGap;
    for (const auto& line : card.hint) {
        face.write(g, line, kCardPadX, y, Font::Hint, 0x4a4663);
        y += kCardLine;
    }
    g.Restore(state);
}

void paint_halo(Gdiplus::Graphics& g, const Area& halo, double unit) {
    Gdiplus::GraphicsPath path;
    rounded_path(path, halo, 11 * unit);
    for (int i = 0; i < 8; ++i) {
        Gdiplus::Pen glow(color(kPeriwinkle, 0.02 + 0.008 * i), float((22 - 2 * i) * unit));
        g.DrawPath(&glow, &path);
    }
    const std::pair<std::uint32_t, double> rings[] = {{0xffffff, 5.5}, {kPeriwinkleDeep, 3.5}, {kPeriwinkle, 2.0}};
    for (const auto& ring : rings) {
        Gdiplus::Pen pen(color(ring.first), float(ring.second * unit));
        g.DrawPath(&pen, &path);
    }
}

LRESULT CALLBACK pass_through(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_NCHITTEST) return HTTRANSPARENT;
    if (message == WM_CLOSE) return 0;
    return DefWindowProcW(window, message, wparam, lparam);
}

class Pane {
public:
    Pane() = default;
    Pane(const Pane&) = delete;
    Pane& operator=(const Pane&) = delete;
    ~Pane() {
        if (window) DestroyWindow(window);
    }

    bool open(HINSTANCE instance) {
        window = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                                 kClass, L"", WS_POPUP, 0, 0, 1, 1, nullptr, nullptr, instance, nullptr);
        if (!window) return false;
        wchar_t capture[4] = {};
        if (GetEnvironmentVariableW(L"STARFALL_OVERLAY_CAPTURE", capture, 4) != 1 || capture[0] != L'1')
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        return true;
    }

    template <class Paint>
    void show(const Area& bounds, double opacity, const std::string& key, Paint paint) {
        const Area snapped{std::floor(bounds.x), std::floor(bounds.y), std::ceil(bounds.w), std::ceil(bounds.h)};
        POINT corner{static_cast<LONG>(snapped.x), static_cast<LONG>(snapped.y)};
        const auto alpha = static_cast<BYTE>(std::lround(std::min(std::max(opacity, 0.0), 1.0) * 255));
        const Vec2 phase = bounds.corner() - snapped.corner();
        const std::string full = key + '|' + std::to_string(phase.x) + ',' + std::to_string(phase.y);
        const bool stale = !shown || full != drawn;
        if (!stale && corner.x == spot.x && corner.y == spot.y && alpha == faded) return;
        if (stale && !surface.draw(Area{snapped.x, snapped.y, snapped.w + 1, snapped.h + 1}, paint)) return;
        BLENDFUNCTION blend{AC_SRC_OVER, 0, alpha, AC_SRC_ALPHA};
        POINT origin{0, 0};
        SIZE size = surface.size;
        if (!UpdateLayeredWindow(window, nullptr, &corner, &size, surface.dc, &origin, 0, &blend, ULW_ALPHA)) return;
        drawn = full;
        spot = corner;
        faded = alpha;
        if (!shown) {
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
            shown = true;
        }
    }
    void hide() {
        if (shown) ShowWindow(window, SW_HIDE);
        shown = false;
    }

private:
    HWND window = nullptr;
    Surface surface;
    std::string drawn;
    POINT spot{0, 0};
    BYTE faded = 0;
    bool shown = false;
};

class Desktop final : public Host {
public:
    Typeface face;

    Vec2 pointer() override {
        POINT p{};
        GetCursorPos(&p);
        return {double(p.x), double(p.y)};
    }
    Display display_at(Vec2 point) override {
        const HMONITOR monitor = MonitorFromPoint({static_cast<LONG>(point.x), static_cast<LONG>(point.y)}, MONITOR_DEFAULTTONEAREST);
        MONITORINFO info{};
        info.cbSize = sizeof(info);
        if (!GetMonitorInfoW(monitor, &info)) return {{0, 0, 1920, 1080}, 1};
        UINT x = 96, y = 96;
        if (FAILED(GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &x, &y)) || !x) x = 96;
        const RECT r = info.rcMonitor;
        return {{double(r.left), double(r.top), double(r.right - r.left), double(r.bottom - r.top)}, x / 96.0};
    }
    double text_width(const std::string& text, Font font) override { return face.width(text, font); }
};

void paint_annotations(Gdiplus::Graphics& g, const std::vector<Annotation>& items, const Area& screen, const Typeface& face) {
    g.SetSmoothingMode(Gdiplus::SmoothingModeAntiAlias);
    for (const auto& item : items) {
        const Gdiplus::Color ink(parse_hex_rgba(item.color, 0xffd6a43au));
        Gdiplus::Pen pen(ink, 3.0f);
        switch (item.kind) {
            case AnnotationKind::Circle: {
                const Area bounds = item.rect ? item.rect->area() : Area{item.point->x, item.point->y, 0, 0}.grown(28);
                g.DrawEllipse(&pen, rectf(bounds));
                break;
            }
            case AnnotationKind::Box: {
                Gdiplus::GraphicsPath path;
                rounded_path(path, item.rect->area(), 9);
                Gdiplus::SolidBrush fill(color(ink.GetValue(), ink.GetA() / 1530.0));
                g.FillPath(&fill, &path);
                g.DrawPath(&pen, &path);
                break;
            }
            case AnnotationKind::Arrow: {
                const Vec2 a = *item.from, b = *item.to, delta = b - a;
                const double length = std::hypot(delta.x, delta.y);
                if (length == 0) break;
                const Vec2 head = delta * std::min(1.0, 16.0 / length);
                const Vec2 base = b - head, side{-head.y * 0.48, head.x * 0.48};
                const auto pt = [](Vec2 v) { return Gdiplus::PointF(float(v.x), float(v.y)); };
                const Gdiplus::PointF triangle[] = {pt(b), pt(base + side), pt(base - side)};
                Gdiplus::SolidBrush fill(ink);
                g.DrawLine(&pen, pt(a), pt(base));
                g.FillPolygon(&fill, triangle, 3);
                break;
            }
            case AnnotationKind::Text: {
                if (screen.w < 32 || screen.h < 40) break;
                const Vec2 at = item.point ? *item.point : item.rect->area().corner();
                const auto wide = sfw::widen(*item.text);
                Gdiplus::StringFormat format;
                format.SetFormatFlags(Gdiplus::StringFormatFlagsNoWrap);
                format.SetTrimming(Gdiplus::StringTrimmingEllipsisCharacter);
                format.SetAlignment(Gdiplus::StringAlignmentCenter);
                format.SetLineAlignment(Gdiplus::StringAlignmentCenter);
                const auto* font = face.font(Font::Title);
                Gdiplus::RectF measured;
                g.MeasureString(wide.c_str(), -1, font, Gdiplus::PointF(0, 0), &format, &measured);
                const Area bounds = Area{at.x, at.y, std::min(screen.w - 4, std::ceil(double(measured.Width)) + 24), 34}
                                        .held_in(screen.grown(-2));
                Gdiplus::GraphicsPath path;
                rounded_path(path, bounds, 17);
                Gdiplus::SolidBrush fill(Gdiplus::Color(parse_hex_rgba(item.bg_color, 0xcc111827u)));
                Gdiplus::SolidBrush white(color(0xffffff));
                pen.SetWidth(1.5f);
                g.FillPath(&fill, &path);
                g.DrawPath(&pen, &path);
                g.SetTextRenderingHint(Gdiplus::TextRenderingHintAntiAliasGridFit);
                g.DrawString(wide.c_str(), -1, font, rectf(bounds.grown(-5)), &format, &white);
                break;
            }
        }
    }
}

struct Panes {
    Pane halo, card, ripple, star, annotations;

    bool open(HINSTANCE instance) {
        return halo.open(instance) && card.open(instance) && ripple.open(instance) && star.open(instance) && annotations.open(instance);
    }

    void present(const Overlay& o, const Desktop& desktop, double now) {
        if (o.annotations.empty()) {
            annotations.hide();
        } else {
            const Area screen = o.annotations_display.area;
            const double fade = o.annotations_ttl <= 0
                ? 1.0
                : std::clamp((o.annotations_since + o.annotations_ttl - now) / std::min(o.annotations_ttl, kAnnotationFade), 0.0, 1.0);
            annotations.show(screen, fade, std::to_string(o.annotations_generation),
                             [&](Gdiplus::Graphics& g) { paint_annotations(g, o.annotations, screen, desktop.face); });
        }
        const double opacity = o.annotations_only ? 0 : o.opacity(now);
        if (opacity <= 0) {
            halo.hide();
            card.hide();
            ripple.hide();
            star.hide();
            return;
        }
        const double unit = o.display.unit;
        const std::string stamp = std::to_string(o.guide_generation) + ':' + std::to_string(unit);
        if (o.guided && o.guide.has_halo) {
            const Area ring = o.guide.halo;
            const double pulse = 0.5 - 0.5 * std::cos(now * kPi * 2 / 1.8);
            halo.show(ring.grown(14 * unit), opacity * (0.7 + 0.3 * pulse), stamp,
                      [&](Gdiplus::Graphics& g) { paint_halo(g, ring, unit); });
        } else {
            halo.hide();
        }
        if (o.guided && !o.guide.card.empty()) {
            const Area sheet{o.guide.card_at.x, o.guide.card_at.y, o.guide.card.size.x * unit, o.guide.card.size.y * unit};
            card.show(sheet.grown(14 * unit), opacity, stamp,
                      [&](Gdiplus::Graphics& g) { paint_card(g, o.guide.card, o.guide.card_at, unit, desktop.face); });
        } else {
            card.hide();
        }
        if (o.rippling(now)) {
            const Ripple r = o.ripple;
            const double out = 1 - std::pow(2.0, -10 * progress(now, r.began, r.lasts));
            const double radius = 14 * unit * (r.from + (r.to - r.from) * out);
            ripple.show(Area{r.center.x, r.center.y, 0, 0}.grown(14 * unit * r.to + 4 * unit), opacity * 0.82 * (1 - out),
                        std::to_string(now), [&](Gdiplus::Graphics& g) { paint_ring(g, r.center, radius, 2 * unit, r.color, 1); });
        } else {
            ripple.hide();
        }
        const Vec2 tip = o.tip(now);
        const Vec2 center = tip + kStarCenter * unit;
        const bool working = o.phase == Phase::Thinking || o.phase == Phase::Acting || o.phase == Phase::SkillReplay;
        const bool animated = sfo::lively(o.voice) || working;
        const Look look{o.phase, o.voice, o.has_level ? o.level : o.voice == Voice::Speaking ? 0.35 : 0.0,
                        unit * (0.82 + 0.18 * o.grown(now)), now, o.guided};
        const std::string key = std::to_string(int(o.phase)) + ':' + std::to_string(int(o.voice)) + ':' + std::to_string(int(o.guided)) +
                                ':' + std::to_string(look.scale) + ':' + std::to_string(unit) + ':' + (animated ? std::to_string(now) : "");
        star.show(Area{center.x, center.y, 0, 0}.grown(56 * unit), opacity, key,
                  [&](Gdiplus::Graphics& g) { paint_star(g, tip, look, unit); });
    }
};

struct Inbox {
    CRITICAL_SECTION lock;
    CommandQueue queue;
    HANDLE signal = nullptr;
    bool closed = false;
};

DWORD WINAPI read_stdin(void* context) {
    Inbox& inbox = *static_cast<Inbox*>(context);
    const HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
    std::string line;
    bool overlong = false, done = false;
    char chunk[4096];
    DWORD got = 0;
    while (!done && ReadFile(input, chunk, sizeof(chunk), &got, nullptr) && got) {
        for (DWORD i = 0; i < got && !done; ++i) {
            if (chunk[i] != '\n') {
                if (line.size() < kLongestLine) line += chunk[i];
                else overlong = true;
                continue;
            }
            Command command;
            if (!overlong && parse_command(line, command)) {
                done = command.kind == Kind::Quit;
                EnterCriticalSection(&inbox.lock);
                inbox.queue.push(std::move(command));
                LeaveCriticalSection(&inbox.lock);
                SetEvent(inbox.signal);
            }
            line.clear();
            overlong = false;
        }
    }
    EnterCriticalSection(&inbox.lock);
    inbox.closed = true;
    LeaveCriticalSection(&inbox.lock);
    SetEvent(inbox.signal);
    return 0;
}

HANDLE precise_timer() {
    return CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS);
}

void wait(HANDLE signal, HANDLE timer, double deadline) {
    for (;;) {
        DWORD pause = INFINITE;
        bool armed = false;
        if (deadline >= 0) {
            const double left = deadline - seconds();
            if (left <= 0) return;
            pause = static_cast<DWORD>(std::min<double>(std::ceil(left * 1000), 3600000.0));
            LARGE_INTEGER due;
            due.QuadPart = -static_cast<LONGLONG>(std::ceil(left * 1e7));
            armed = timer && SetWaitableTimer(timer, &due, 0, nullptr, nullptr, FALSE);
            if (armed) pause = INFINITE;
        } else if (timer) {
            CancelWaitableTimer(timer);
        }
        const HANDLE handles[] = {signal, timer};
        const DWORD woken = MsgWaitForMultipleObjectsEx(armed ? 2 : 1, handles, pause, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        if (woken == WAIT_OBJECT_0 || woken == WAIT_FAILED) {
            if (armed) CancelWaitableTimer(timer);
            return;
        }
        MSG message;
        while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) DispatchMessageW(&message);
    }
}

int serve() {
    const HINSTANCE instance = GetModuleHandleW(nullptr);
    WNDCLASSW type{};
    type.lpfnWndProc = pass_through;
    type.hInstance = instance;
    type.lpszClassName = kClass;
    if (!RegisterClassW(&type)) return 1;
    Desktop desktop;
    Panes panes;
    if (!panes.open(instance)) return 1;
    static Inbox inbox;
    InitializeCriticalSection(&inbox.lock);
    inbox.signal = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (!inbox.signal) return 1;
    const HANDLE timer = precise_timer();
    const HANDLE reader = CreateThread(nullptr, 0, read_stdin, &inbox, 0, nullptr);
    if (!reader) return 1;
    Overlay overlay;
    for (;;) {
        const double now = seconds();
        std::vector<Command> commands;
        EnterCriticalSection(&inbox.lock);
        Command next;
        while (inbox.queue.pop(next)) commands.push_back(std::move(next));
        const bool closed = inbox.closed;
        LeaveCriticalSection(&inbox.lock);
        for (const Command& command : commands) overlay.apply(command, desktop, now);
        if (overlay.quit || (closed && commands.empty())) break;
        const double pause = overlay.wake(now);
        panes.present(overlay, desktop, now);
        wait(inbox.signal, timer, closed ? now : pause < 0 ? -1 : now + pause);
    }
    if (timer) CloseHandle(timer);
    CloseHandle(reader);
    return 0;
}

int self_test() {
    Desktop desktop;
    Overlay overlay;
    Command command;
    const bool parsed = parse_command(
        "{\"type\":\"guide\",\"display\":{\"x\":0,\"y\":0,\"w\":1920,\"h\":1080},\"step\":{\"index\":1,\"total\":2,"
        "\"rect\":{\"x\":400,\"y\":300,\"w\":120,\"h\":32},\"title\":\"Share\",\"hint\":\"Click it\",\"advance_on\":\"manual_next\"}}",
        command);
    if (parsed) overlay.apply(command, desktop, 1);
    Surface star, card;
    const double unit = overlay.display.unit;
    const Look look{Phase::Observing, Voice::Listening, 0.5, unit, 1, true};
    const bool drew_star = star.draw(Area{0, 0, 112 * unit, 112 * unit}, [&](Gdiplus::Graphics& g) {
        paint_star(g, {40 * unit, 40 * unit}, look, unit);
    });
    const bool drew_card = !overlay.guide.card.empty() &&
                           card.draw(Area{0, 0, overlay.guide.card.size.x * unit, overlay.guide.card.size.y * unit},
                                     [&](Gdiplus::Graphics& g) { paint_card(g, overlay.guide.card, {0, 0}, unit, desktop.face); });
    Surface marks;
    const Area screen{0, 0, 320, 200};
    const bool annotated = parse_command(
        R"({"type":"annotate","display":{"x":0,"y":0,"w":320,"h":200},"items":[)"
        R"({"kind":"circle","point":{"x":40,"y":40}},{"kind":"arrow","from":{"x":10,"y":110},"to":{"x":80,"y":110}},)"
        R"({"kind":"box","rect":{"x":90,"y":30,"w":60,"h":60}},{"kind":"text","point":{"x":310,"y":190},"text":"Mark"}]})",
        command);
    if (annotated) overlay.apply(command, desktop, 2);
    const bool drawn = annotated && marks.draw(screen, [&](Gdiplus::Graphics& g) {
        paint_annotations(g, overlay.annotations, screen, desktop.face);
    });
    const bool cleared = parse_command(R"({"type":"clear_annotations"})", command);
    if (cleared) overlay.apply(command, desktop, 3);
    GdiFlush();
    const auto alpha = [](const Surface& s, double x, double y) {
        return s.bits[static_cast<std::size_t>(y) * s.size.cx + static_cast<std::size_t>(x)] >> 24;
    };
    const bool pixels = drawn && cleared && overlay.annotations.empty() && overlay.guided && alpha(marks, 40, 12) &&
                        alpha(marks, 35, 110) && alpha(marks, 120, 60) && alpha(marks, 300, 180) &&
                        drew_star && drew_card && alpha(star, 56 * unit, 56 * unit) == 255 && alpha(star, 1, 1) == 0 &&
                        alpha(card, card.size.cx / 2.0, card.size.cy / 2.0) == 255;
    const HANDLE timer = precise_timer();
    std::printf("parse=%d pixels=%d high_resolution_timer=%d\n", int(parsed), int(pixels), int(timer != nullptr));
    if (timer) CloseHandle(timer);
    return parsed && pixels ? 0 : 1;
}

}

int main(int argc, char** argv) {
    if (!SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2))
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    Gdiplus::GdiplusStartupInput input;
    ULONG_PTR token = 0;
    if (Gdiplus::GdiplusStartup(&token, &input, nullptr) != Gdiplus::Ok) return 1;
    bool testing = false;
    for (int i = 1; i < argc; ++i) testing = testing || std::strcmp(argv[i], "--self-test") == 0;
    const int code = testing ? self_test() : serve();
    Gdiplus::GdiplusShutdown(token);
    return code;
}
