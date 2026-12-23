#include "Minimize.hpp"
#include "Animations.hpp"
#include "MenuBar.hpp"
#include "AppMenus.hpp"
#include "TrayClicks.hpp"
#include "Workspaces.hpp"
#include "MissionControl.hpp"
#include "Shortcuts.hpp"
#include "Shadow.hpp"

#include <hyprland/src/config/shared/actions/ConfigActions.hpp>
#include <hyprland/src/workspace/HLWorkspace.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/ViewState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowBackend.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/desktop/rule/windowRule/WindowRuleApplicator.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopManager.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <hyprland/src/ipc/s1/S1.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>
#include <hyprland/src/managers/fullscreen/FullscreenController.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <sstream>

namespace {
    std::vector<CHyprSignalListener> g_listeners;
    SP<IPC::Socket1::SCommand>       g_command;
    // In the order they were minimised. The number is the tile's in the Dock (RECIPE_TILE in main.cpp).
    struct Minimized {
        int           id;
        PHLWINDOWREF  window;
        PHLMONITORREF monitor; // where it was
    };
    std::vector<Minimized> g_minimized;
    int                    g_last = 0;

    // Hyprland reads xdg_toplevel.set_minimized and drops it (CWindow::onUpdateState), so an app's own minimise button did nothing here, while
    // the app thought it was minimised.
    std::vector<std::pair<PHLWINDOWREF, CHyprSignalListener>> g_requests;
    void listen(const PHLWINDOW& w) {
        std::erase_if(g_requests, [&](const auto& r) { return r.first.expired() || r.first == w; });
        g_requests.emplace_back(w, w->backend().m_events.stateRequest.listen([ref = PHLWINDOWREF{w}](const Desktop::View::SBackendStateRequest& request) {
            if (request.minimized.value_or(false))
                Minimize::minimize(ref.lock());
        }));
    }

    // As on macOS, a minimised window only comes back when somebody chooses it. Hyprland would also give it the focus by itself, for example
    // for "the last window", so it takes no focus while it is minimised. Two things open the door until the end of the current call: another
    // dock or a switcher that activates the window (CWindow::activate says "urgent" first), and focusing it by name (which shows its workspace first).
    void takesFocus(const PHLWINDOW& w, bool on) {
        auto& rule = w->m_ruleApplicator->noFocus();
        on ? rule.unset(Desktop::Types::PRIORITY_SET_PROP) : rule.set(true, Desktop::Types::PRIORITY_SET_PROP);
    }
    UP<SEventLoopDoLaterLock> g_close;
    void                      open() {
        for (const auto& m : g_minimized)
            if (const auto w = m.window.lock())
                takesFocus(w, true);
        g_close = g_pEventLoopManager->doLaterLock([] {
            for (const auto& m : g_minimized)
                if (const auto w = m.window.lock())
                    takesFocus(w, false);
            for (const auto& m : State::monitorState()->monitors()) // nobody should see where they are kept
                if (m->m_activeSpecialWorkspace && m->m_activeSpecialWorkspace->addressableName() == Minimize::WORKSPACE)
                    m->setSpecialWorkspace(nullptr);
        });
    }

    void changed() { IPC::Socket2::sock()->postEvent({"liquidnix", "minimized"}); }

    std::optional<int> remove(const PHLWINDOW& w) {
        const auto it = std::ranges::find_if(g_minimized, [&](const auto& m) { return m.window == w; });
        if (it == g_minimized.end())
            return {};
        const int id = it->id;
        g_minimized.erase(it);
        if (w)
            takesFocus(w, true);
        changed();
        return id;
    }

    void act(const Config::Actions::ActionResult& result) {
        if (!result)
            Log::logger->log(Log::WARN, "[liquidnix] minimise: {}", result.error().message);
    }

    std::string command(const std::string& request) { // "liquidnix VERB [WINDOW]"
        std::istringstream words(request);
        std::string        name, verb, selector;
        words >> name >> verb >> selector;
        if (verb == "restore-all") {
            for (const auto& w : std::vector(Desktop::windowState()->windows()))
                Minimize::restore(w, false);
            return "ok";
        }
        if (verb == "mission-control")
            return MissionControl::command(selector);
        if (verb == "shortcuts")
            return Shortcuts::command(selector);
        if (verb == "ink")
            return MenuBar::inks();
        if (verb == "item") { // liquidnix item MONITOR X GAP
            int x = 0, gap = 10;
            words >> x >> gap;
            return MenuBar::item(selector, x, gap);
        }
        if (verb == "workspace") { // liquidnix workspace MONITOR X Y W H
            CBox box;
            words >> box.x >> box.y >> box.w >> box.h;
            return Workspaces::mark(selector, box);
        }
        if (verb == "tray") { // liquidnix tray PID
            TrayClicks::shell(atoi(selector.c_str()));
            return "ok";
        }
        if (verb == "items") { // liquidnix items MONITOR GAP
            int gap = 10;
            words >> gap;
            return MenuBar::items(selector, gap);
        }
        if (verb == "menus")
            return AppMenus::command(request.substr(request.find("menus") + 5));
        if (verb == "choose") { // liquidnix choose X Y: colours the window there and says which it is; without a place: none
            double     y = 0;
            const bool some = !selector.empty() && words >> y;
            const auto w    = some ? Desktop::viewState()->hitTest().windowAt({atof(selector.c_str()), y}, Desktop::View::RESERVED_EXTENTS | Desktop::View::ALLOW_FLOATING) : nullptr;
            MacShadow::tint(w);
            return w ? std::format("{:#x}", (uintptr_t)w.get()) : "none";
        }
        if (verb == "picture") { // liquidnix picture WINDOW FILE [plain]
            std::string file, plain;
            words >> file >> plain;
            const auto w = Desktop::viewState()->query().selector(selector).runWindow();
            return !w ? "no such window" : file.empty() ? "no file" : Animations::picture(w, file, plain != "plain");
        }
        if (verb == "minimized") { // for the Dock: number, address, monitor and the size with its title bar
            std::string all;
            for (const auto& m : g_minimized)
                if (const auto w = m.window.lock()) {
                    const auto monitor = m.monitor.lock();
                    const auto size    = Animations::size(m.id);
                    all += std::format("{} {:#x} {} {} {}\n", m.id, (uintptr_t)w.get(), monitor ? monitor->m_name : "", size.x, size.y);
                }
            return all;
        }
        if (verb != "minimize" && verb != "restore")
            return "usage: hyprctl liquidnix minimize|restore address:0x... | restore-all | minimized | ink | mission-control [on|off]";
        const auto window = selector.empty() ? Desktop::focusState()->window() : Desktop::viewState()->query().selector(selector).runWindow();
        if (!window)
            return "no such window";
        verb == "minimize" ? Minimize::minimize(window) : Minimize::restore(window);
        return "ok";
    }
}

bool Minimize::is(const PHLWINDOW& w) { return w && w->mapped() && w->m_workspace && w->m_workspace->addressableName() == WORKSPACE; }

void Minimize::minimize(const PHLWINDOW& w) {
    if (!w || !w->mapped() || is(w))
        return;
    if (Fullscreen::controller()->isFullscreen(w)) // macOS turns the button off in full screen
        return;
    g_last = g_last % 4000 + 1;
    Animations::minimize(w, g_last);
    g_minimized.push_back({g_last, w, w->m_monitor});
    act(Config::Actions::moveToWorkspace(WORKSPACE, true, w));
    takesFocus(w, false);
    changed();
}

// Comes back to the space that is on the screen now, not to the one it left, as on macOS.
void Minimize::restore(const PHLWINDOW& w, bool focus) {
    const auto monitor = Desktop::focusState()->monitor();
    if (!is(w) || !monitor || !monitor->m_activeWorkspace)
        return;
    act(Config::Actions::moveToWorkspace(monitor->m_activeWorkspace, true, w));
    if (const auto id = remove(w))
        Animations::restore(w, *id);
    if (focus)
        act(Config::Actions::focus(w));
}

void Minimize::init(HANDLE handle) {
    auto& bus = Event::bus()->m_events;
    for (const auto& w : Desktop::windowState()->windows())
        listen(w);
    g_listeners.push_back(bus.window.open.listen([](PHLWINDOW w) { listen(w); }));
    g_listeners.push_back(bus.window.minimize.listen([](PHLWINDOW w, bool on) { on ? minimize(w) : restore(w); }));
    // Other docks and switchers only activate a window.
    g_listeners.push_back(bus.window.urgent.listen([](PHLWINDOW w) {
        if (is(w))
            open();
    }));
    g_listeners.push_back(bus.workspace.specialActive.listen([](PHLWORKSPACE workspace, PHLMONITOR) {
        if (workspace && workspace->addressableName() == WORKSPACE)
            open();
    }));
    g_listeners.push_back(bus.window.active.listen([](PHLWINDOW w, Desktop::eFocusReason) {
        if (is(w))
            restore(w, false);
    }));
    g_listeners.push_back(bus.window.close.listen([](PHLWINDOW w) {
        if (const auto id = remove(w))
            Animations::forget(*id);
    }));
    g_command = HyprlandAPI::registerHyprCtlCommand(handle, {"liquidnix", IPC::Socket1::COMMAND_MATCH_PREFIX, [](const IPC::Socket1::SRequest& r) -> IPC::Socket1::SResponse { return {command(r.command)}; }});
}

void Minimize::release(HANDLE handle) {
    g_listeners.clear();
    g_requests.clear();
    g_close.reset();
    HyprlandAPI::unregisterHyprCtlCommand(handle, g_command);
    for (const auto& w : std::vector(Desktop::windowState()->windows()))
        restore(w, false);
}
