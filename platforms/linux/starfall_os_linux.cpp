#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

#include <chrono>
#include <cstdio>
#include <fstream>
#include <iostream>
#include <iterator>
#include <sstream>
#include <unordered_map>

#include "os_bridge_linux.h"

namespace {

using Clock = std::chrono::steady_clock;

constexpr int kTimeoutMs = 2000;
constexpr int kGrabTimeoutMs = 10000;
constexpr std::size_t kMaxOutput = 2u << 20;
constexpr std::size_t kMaxFrame = 32u << 20;

int remaining_ms(Clock::time_point deadline) {
    const auto left = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - Clock::now()).count();
    return left > 0 ? static_cast<int>(left) : 0;
}

pid_t spawn(const std::vector<std::string>& args, int in, int out) {
    std::vector<std::string> copy = args;
    std::vector<char*> argv;
    for (auto& arg : copy) argv.push_back(&arg[0]);
    argv.push_back(nullptr);
    const pid_t child = fork();
    if (child != 0) return child;
    const int null = ::open("/dev/null", O_RDWR);
    if (null < 0 || dup2(in >= 0 ? in : null, STDIN_FILENO) < 0 ||
        dup2(out >= 0 ? out : null, STDOUT_FILENO) < 0 || dup2(null, STDERR_FILENO) < 0)
        _exit(127);
    if (null > STDERR_FILENO) close(null);
    signal(SIGPIPE, SIG_DFL);
    setsid();
    execvp(argv[0], argv.data());
    _exit(127);
}

bool finished(pid_t child, Clock::time_point deadline, int& status) {
    for (;;) {
        const pid_t done = waitpid(child, &status, WNOHANG);
        if (done == child) return true;
        if (done < 0 || !remaining_ms(deadline)) return false;
        usleep(5000);
    }
}

bool exited_cleanly(int status) { return WIFEXITED(status) && WEXITSTATUS(status) == 0; }

bool settle(pid_t child, Clock::time_point deadline) {
    int status = 0;
    if (finished(child, deadline, status)) return exited_cleanly(status);
    kill(child, SIGKILL);
    waitpid(child, &status, 0);
    return false;
}

bool open_pipe(int (&ends)[2]) {
    if (pipe(ends) != 0) return false;
    fcntl(ends[0], F_SETFD, FD_CLOEXEC);
    fcntl(ends[1], F_SETFD, FD_CLOEXEC);
    return true;
}

sfl::os::Output capture_with(const std::vector<std::string>& args, int timeout_ms, std::size_t max_bytes) {
    sfl::os::Output result;
    int ends[2];
    if (!open_pipe(ends)) return result;
    const pid_t child = spawn(args, -1, ends[1]);
    close(ends[1]);
    if (child < 0) {
        close(ends[0]);
        return result;
    }
    const auto deadline = Clock::now() + std::chrono::milliseconds(timeout_ms);
    pollfd watched{ends[0], POLLIN, 0};
    char chunk[4096];
    while (result.text.size() <= max_bytes && poll(&watched, 1, remaining_ms(deadline)) > 0) {
        const ssize_t got = read(ends[0], chunk, sizeof(chunk));
        if (got <= 0) break;
        result.text.append(chunk, static_cast<std::size_t>(got));
    }
    close(ends[0]);
    result.ok = settle(child, deadline) && result.text.size() <= max_bytes;
    return result;
}

sfl::os::Output capture(const std::vector<std::string>& args) {
    return capture_with(args, kTimeoutMs, kMaxOutput);
}

bool feed(const std::vector<std::string>& args, const std::string& input) {
    int ends[2];
    if (!open_pipe(ends)) return false;
    fcntl(ends[1], F_SETFL, O_NONBLOCK);
    const pid_t child = spawn(args, ends[0], -1);
    close(ends[0]);
    if (child < 0) {
        close(ends[1]);
        return false;
    }
    const auto deadline = Clock::now() + std::chrono::milliseconds(kTimeoutMs);
    pollfd watched{ends[1], POLLOUT, 0};
    std::size_t sent = 0;
    while (sent < input.size() && poll(&watched, 1, remaining_ms(deadline)) > 0) {
        const ssize_t put = write(ends[1], input.data() + sent, input.size() - sent);
        if (put <= 0) break;
        sent += static_cast<std::size_t>(put);
    }
    close(ends[1]);
    return settle(child, deadline) && sent == input.size();
}

bool launch(const std::vector<std::string>& args, int wait_ms) {
    while (waitpid(-1, nullptr, WNOHANG) > 0) {
    }
    const pid_t child = spawn(args, -1, -1);
    if (child < 0) return false;
    int status = 0;
    return !finished(child, Clock::now() + std::chrono::milliseconds(wait_ms), status) || exited_cleanly(status);
}

bool has_tool(const std::string& name) {
    static std::unordered_map<std::string, bool> cache;
    const auto hit = cache.find(name);
    if (hit != cache.end()) return hit->second;
    const char* value = std::getenv("PATH");
    std::istringstream path(value ? value : "");
    bool found = false;
    for (std::string dir; std::getline(path, dir, ':');) {
        const std::string file = dir + "/" + name;
        struct stat info {};
        if (!dir.empty() && stat(file.c_str(), &info) == 0 && S_ISREG(info.st_mode) && access(file.c_str(), X_OK) == 0) {
            found = true;
            break;
        }
    }
    cache.emplace(name, found);
    return found;
}

sfl::os::Output grab(const std::string& tool) {
    if (tool == "import") {
        sfl::os::Output frame = capture_with(sfl::os::capture_command(tool, "-"), kGrabTimeoutMs, kMaxFrame);
        frame.ok = frame.ok && !frame.text.empty();
        return frame;
    }
    sfl::os::Output frame;
    char dir[] = "/tmp/starfall-XXXXXX";
    if (!mkdtemp(dir)) return frame;
    const std::string path = std::string(dir) + "/frame.jpg";
    const pid_t child = spawn(sfl::os::capture_command(tool, path), -1, -1);
    if (child > 0 && settle(child, Clock::now() + std::chrono::milliseconds(kGrabTimeoutMs))) {
        std::ifstream file(path, std::ios::binary);
        frame.text.assign(std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>());
        frame.ok = !frame.text.empty() && frame.text.size() <= kMaxFrame;
    }
    unlink(path.c_str());
    rmdir(dir);
    return frame;
}

std::string process_name(long pid) {
    std::ifstream comm("/proc/" + std::to_string(pid) + "/comm");
    std::string name;
    std::getline(comm, name);
    return name;
}

sfl::os::Host system_host() {
    sfl::os::Host host;
    host.env = sfl::process_env();
    host.run = capture;
    host.run_stdin = feed;
    host.launch = launch;
    host.has_tool = has_tool;
    host.grab = grab;
    host.open = [](const std::string& url) { return launch({"xdg-open", url}, kTimeoutMs); };
    host.process_name = process_name;
    host.now_ms = [] {
        return static_cast<std::int64_t>(std::chrono::duration_cast<std::chrono::milliseconds>(
                                             std::chrono::system_clock::now().time_since_epoch())
                                             .count());
    };
    return host;
}

int self_test() {
    int failures = 0;
    const auto check = [&](bool condition, const char* what) {
        if (!condition) {
            ++failures;
            std::fprintf(stderr, "self-test failed: %s\n", what);
        }
    };
    sfl::os::Host host = system_host();
    host.open = [](const std::string&) { return false; };
    check(host.has_tool("sh") && !host.has_tool("starfall-no-such-tool"), "tool lookup");
    check(host.run_stdin({"cat"}, std::string(300000, 'x')), "stdin pipe");
    check(!host.run_stdin({"false"}, std::string(300000, 'x')), "stdin pipe failure");
    check(!host.launch({"starfall-no-such-tool"}, kTimeoutMs), "launch failure");
    sfl::os::Request request;
    sfl::os::Reply rejected;
    check(sfl::os::parse_request(R"({"op":"element_at","args":{"x":1,"y":2}})", request, rejected) && request.y == 2,
          "parser");
    check(!sfl::os::parse_request(R"({"op":"nope"})", request, rejected), "unknown op");
    check(sfl::os::web_url("https://example.com"), "https url");
    for (const char* bad : {"file:///etc/passwd", "javascript:alert(1)", "https://", "mailto:a@b.co"})
        check(!sfl::os::web_url(bad), bad);
    sfl::Json parsed;
    const std::string permissions = sfl::os::handle(R"({"op":"permissions"})", host).json;
    check(sfl::JsonReader(permissions).document(parsed) && parsed.get("accessibility"), "permissions");
    parsed = sfl::Json();
    const std::string audio = sfl::os::handle(R"({"op":"audio_caps"})", host).json;
    check(sfl::JsonReader(audio).document(parsed) && parsed.get("mic_available"), "audio_caps");
    const sfl::os::Reply stopped = sfl::os::handle(R"({"op":"stop_stream","args":{}})", host);
    check(stopped.ok && !stopped.quit && stopped.json == R"({"ok":true})", "stop_stream");
    std::istringstream in("{\"op\":\"nope\"}\n{\"op\":\"stop_stream\"}\n{\"op\":\"quit\"}\n{\"op\":\"audio_caps\"}\n");
    std::ostringstream out;
    sfl::os::serve(in, out, host);
    const std::string lines = out.str();
    check(lines.find("unknown_op") != std::string::npos && lines.find("{\"ok\":true}") != std::string::npos &&
              lines.find("mic_available") == std::string::npos,
          "daemon loop");
    if (!failures) std::puts("self-test: ok");
    return failures ? 1 : 0;
}

}

int main(int argc, char** argv) {
    signal(SIGPIPE, SIG_IGN);
    const std::vector<std::string> args(argv + 1, argv + argc);
    if (args.size() == 1 && args[0] == "--self-test") return self_test();
    const sfl::os::Host host = system_host();
    if (args.size() == 1 && args[0] == "--daemon") {
        sfl::os::serve(std::cin, std::cout, host);
        return 0;
    }
    sfl::os::Request request;
    sfl::os::Reply reply = sfl::os::failure(
        "invalid_request", "usage: starfall-os-linux --daemon | --self-test | --rpc [json] | <op> [args-json]");
    bool parsed = false;
    if (!args.empty() && args.size() <= 2 && args[0] == "--rpc") {
        std::string line;
        if (args.size() == 2) {
            line = args[1];
        } else {
            char c = 0;
            while (line.size() <= sfl::os::kMaxRequest && std::cin.get(c)) line += c;
        }
        parsed = sfl::os::parse_request(line, request, reply);
    } else if (!args.empty() && args.size() <= 2 && args[0].compare(0, 1, "-") != 0) {
        std::string op = args[0];
        for (char& c : op)
            if (c == '-') c = '_';
        sfl::Json json;
        json.type = sfl::Json::Object;
        bool readable = true;
        if (args.size() == 2 && op == "open_url") {
            sfl::Json url;
            url.type = sfl::Json::String;
            url.text = args[1];
            json.fields.emplace_back("url", url);
        } else if (args.size() == 2) {
            json = sfl::Json();
            readable = sfl::JsonReader(args[1]).document(json);
        }
        if (readable) parsed = sfl::os::build_request(op, json, request, reply);
    }
    if (parsed) reply = sfl::os::run(request, host);
    std::cout << reply.json << '\n';
    return reply.ok ? 0 : 1;
}
