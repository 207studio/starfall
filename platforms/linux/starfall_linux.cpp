#include "core.h"

#include <glib-unix.h>
#include <gtk/gtk.h>
#include <webkit2/webkit2.h>

#include <sys/stat.h>
#include <unistd.h>

#include <cerrno>
#include <cstdio>

namespace {

struct Hud {
    sfl::HudConfig config;
    sfl::LineBuffer input;
    GtkWindow* window = nullptr;
    WebKitWebView* view = nullptr;
    guint retry = 0;
};

std::vector<char*> argv_of(std::vector<std::string>& args) {
    std::vector<char*> argv;
    for (auto& arg : args) argv.push_back(&arg[0]);
    argv.push_back(nullptr);
    return argv;
}

bool xdg_open(const std::string& url) {
    if (!sfl::openable_url(url)) return false;
    std::vector<std::string> args{"xdg-open", url};
    auto argv = argv_of(args);
    return g_spawn_async(nullptr, argv.data(), nullptr, G_SPAWN_SEARCH_PATH, nullptr, nullptr, nullptr, nullptr);
}

std::string atspi_bus_address() {
    auto args = sfl::atspi_address_command();
    auto argv = argv_of(args);
    gchar* out = nullptr;
    gint status = 0;
    const bool ran = g_spawn_sync(nullptr, argv.data(), nullptr,
                                  static_cast<GSpawnFlags>(G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL), nullptr,
                                  nullptr, &out, nullptr, &status, nullptr);
    const std::string reply = ran && status == 0 && out ? out : "";
    g_free(out);
    return sfl::parse_atspi_address(reply);
}

int self_test(const std::vector<std::string>& args) {
    const sfl::Env env = sfl::process_env();
    const sfl::HudConfig config = sfl::load_config(env, args);
    const sfl::Session session = sfl::detect_session(env);
    const bool bus = sfl::atspi_expected(env) && !atspi_bus_address().empty();
    sfl::OverlayCommand command;
    const bool ok = sfl::is_loopback_url(config.url) && sfl::parse_command("{\"type\":\"quit\"}", command) &&
                    command.kind == sfl::OverlayCommand::Quit;
    std::printf("url=%s\nsession=%s\natspi=%s\nwebkit=%u.%u.%u\nself-test=%s\n", config.url.c_str(),
                sfl::session_name(session), bus ? "available" : "unavailable", webkit_get_major_version(),
                webkit_get_minor_version(), webkit_get_micro_version(), ok ? "ok" : "failed");
    return ok ? 0 : 1;
}

void place(Hud& hud, const sfl::OverlayCommand& command) {
    if (command.at.present) {
        gtk_window_move(hud.window, command.at.value.x, command.at.value.y);
    } else if (command.display.present) {
        const sfl::Rect& display = command.display.value;
        const long long x = static_cast<long long>(display.x) + display.w - hud.config.width - 24;
        gtk_window_move(hud.window, static_cast<int>(x), display.y + 48);
    }
}

void set_visible(const Hud& hud, bool visible) {
    webkit_web_view_evaluate_javascript(hud.view, sfl::visibility_script(visible), -1, nullptr, nullptr, nullptr, nullptr,
                                        nullptr);
}

void apply(Hud& hud, const std::string& line) {
    sfl::OverlayCommand command;
    if (!sfl::parse_command(line, command)) return;
    GtkWidget* widget = GTK_WIDGET(hud.window);
    switch (command.kind) {
        case sfl::OverlayCommand::Summon:
            place(hud, command);
            gtk_window_set_focus_on_map(hud.window, TRUE);
            gtk_widget_show_all(widget);
            gtk_window_present(hud.window);
            gtk_widget_grab_focus(GTK_WIDGET(hud.view));
            set_visible(hud, true);
            break;
        case sfl::OverlayCommand::Show:
        case sfl::OverlayCommand::Guide:
            gtk_window_set_focus_on_map(hud.window, FALSE);
            gtk_widget_show_all(widget);
            set_visible(hud, true);
            break;
        case sfl::OverlayCommand::Dismiss:
        case sfl::OverlayCommand::Hide:
            gtk_widget_hide(widget);
            set_visible(hud, false);
            break;
        case sfl::OverlayCommand::Quit:
            gtk_main_quit();
            return;
        case sfl::OverlayCommand::VoiceState:
            break;
    }
    webkit_web_view_evaluate_javascript(hud.view, sfl::event_script(line).c_str(), -1, nullptr, nullptr, nullptr, nullptr,
                                        nullptr);
}

gboolean on_stdin(gint fd, GIOCondition, gpointer data) {
    Hud& hud = *static_cast<Hud*>(data);
    char chunk[4096];
    const ssize_t count = read(fd, chunk, sizeof chunk);
    if (count < 0 && (errno == EINTR || errno == EAGAIN)) return G_SOURCE_CONTINUE;
    if (count <= 0) {
        gtk_main_quit();
        return G_SOURCE_REMOVE;
    }
    for (const auto& line : hud.input.feed(chunk, static_cast<std::size_t>(count))) apply(hud, line);
    return G_SOURCE_CONTINUE;
}

bool stdin_is_controlled() {
    struct stat info {};
    return fstat(STDIN_FILENO, &info) == 0 && (S_ISFIFO(info.st_mode) || S_ISSOCK(info.st_mode));
}

gboolean on_decide_policy(WebKitWebView*, WebKitPolicyDecision* decision, WebKitPolicyDecisionType type, gpointer data) {
    if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) return FALSE;
    const Hud& hud = *static_cast<Hud*>(data);
    auto* action = webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(decision));
    const char* uri = webkit_uri_request_get_uri(webkit_navigation_action_get_request(action));
    const std::string url = uri ? uri : "";
    if (type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION && sfl::same_origin(url, hud.config.url)) return FALSE;
    if (webkit_navigation_action_is_user_gesture(action)) xdg_open(url);
    webkit_policy_decision_ignore(decision);
    return TRUE;
}

gboolean reload(gpointer data) {
    Hud& hud = *static_cast<Hud*>(data);
    hud.retry = 0;
    webkit_web_view_load_uri(hud.view, hud.config.url.c_str());
    return G_SOURCE_REMOVE;
}

gboolean on_load_failed(WebKitWebView*, WebKitLoadEvent, const char*, GError* error, gpointer data) {
    Hud& hud = *static_cast<Hud*>(data);
    if (!g_error_matches(error, WEBKIT_NETWORK_ERROR, WEBKIT_NETWORK_ERROR_CANCELLED) && !hud.retry)
        hud.retry = g_timeout_add_seconds(2, reload, data);
    return FALSE;
}

void on_load_changed(WebKitWebView*, WebKitLoadEvent event, gpointer data) {
    if (event != WEBKIT_LOAD_FINISHED) return;
    const Hud& hud = *static_cast<Hud*>(data);
    set_visible(hud, gtk_widget_get_visible(GTK_WIDGET(hud.window)) != FALSE);
}

gboolean on_delete(GtkWidget* widget, GdkEvent*, gpointer data) {
    if (!stdin_is_controlled()) return FALSE;
    gtk_widget_hide(widget);
    if (auto* hud = static_cast<Hud*>(data)) set_visible(*hud, false);
    return TRUE;
}

void share_secret(const Hud& hud, const std::string& secret) {
    if (secret.empty()) return;
    WebKitUserScript* script =
        webkit_user_script_new(sfl::secret_script(secret, hud.config.url).c_str(), WEBKIT_USER_CONTENT_INJECT_TOP_FRAME,
                               WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START, nullptr, nullptr);
    webkit_user_content_manager_add_script(webkit_web_view_get_user_content_manager(hud.view), script);
    webkit_user_script_unref(script);
}

void build(Hud& hud, const std::string& secret) {
    hud.window = GTK_WINDOW(gtk_window_new(GTK_WINDOW_TOPLEVEL));
    GtkWidget* widget = GTK_WIDGET(hud.window);
    gtk_window_set_title(hud.window, "Starfall");
    gtk_window_set_default_size(hud.window, hud.config.width, hud.config.height);
    gtk_window_set_decorated(hud.window, FALSE);
    gtk_window_set_keep_above(hud.window, TRUE);
    gtk_window_set_skip_taskbar_hint(hud.window, TRUE);
    gtk_window_stick(hud.window);
    gtk_widget_set_app_paintable(widget, TRUE);
    if (GdkVisual* visual = gdk_screen_get_rgba_visual(gtk_widget_get_screen(widget)))
        gtk_widget_set_visual(widget, visual);

    hud.view = WEBKIT_WEB_VIEW(webkit_web_view_new());
    const GdkRGBA clear{0, 0, 0, 0};
    webkit_web_view_set_background_color(hud.view, &clear);
    gtk_container_add(GTK_CONTAINER(hud.window), GTK_WIDGET(hud.view));

    g_signal_connect(hud.view, "decide-policy", G_CALLBACK(on_decide_policy), &hud);
    g_signal_connect(hud.view, "load-failed", G_CALLBACK(on_load_failed), &hud);
    g_signal_connect(hud.view, "load-changed", G_CALLBACK(on_load_changed), &hud);
    g_signal_connect(hud.window, "delete-event", G_CALLBACK(on_delete), &hud);
    g_signal_connect(hud.window, "destroy", G_CALLBACK(gtk_main_quit), nullptr);
    share_secret(hud, secret);
    webkit_web_view_load_uri(hud.view, hud.config.url.c_str());
}

}

int main(int argc, char** argv) {
    const std::vector<std::string> args(argv + (argc > 0), argv + argc);
    for (const auto& arg : args)
        if (arg == "--self-test") return self_test(args);

    const sfl::Env env = sfl::process_env();
    if (sfl::overlay_disabled(env)) return 0;
    if (!gtk_init_check(&argc, &argv)) {
        std::fprintf(stderr, "starfall-hud: no graphical session (%s)\n", sfl::session_name(sfl::detect_session(env)));
        return 1;
    }
    Hud hud;
    hud.config = sfl::load_config(env, args);
    build(hud, env("STARFALL_SECRET"));
    if (stdin_is_controlled())
        g_unix_fd_add(STDIN_FILENO, static_cast<GIOCondition>(G_IO_IN | G_IO_HUP | G_IO_ERR), on_stdin, &hud);
    else
        gtk_widget_show_all(GTK_WIDGET(hud.window));
    gtk_main();
    return 0;
}
