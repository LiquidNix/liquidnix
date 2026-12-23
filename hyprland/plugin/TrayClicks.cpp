#include "TrayClicks.hpp"
#include "BarPills.hpp"

#include <hyprland/src/desktop/state/LayerState.hpp>
#include <hyprland/src/desktop/view/LayerSurface.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/protocols/LayerShell.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <csignal>
#include <format>
#include <linux/input-event-codes.h>
#include <vector>

namespace {
    std::vector<CHyprSignalListener> g_listeners;
    int                              g_shell = 0;
    bool                             g_taken = false; // the press: then the release, too

    // "MONITOR NUMBER COUNT X WIDTH" of the icon at this place, or nothing.
    std::string at(const Vector2D& p) {
        const auto focus = g_pSeatManager->m_state.pointerFocus.lock();
        for (const auto& monitor : State::monitorState()->monitors())
            for (const int level : {2 /* top */, 3 /* overlay, for BarReveal */})
                for (const auto& ref : monitor->m_layerSurfaceLayers[level]) {
                    const auto layer = ref.lock();
                    const auto root  = layer && layer->m_namespace == "waybar" && layer->m_layerSurface ? layer->m_layerSurface->m_surface.lock() : nullptr;
                    if (!root || root != focus)
                        continue;
                    const double left  = layer->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT).x;
                    const auto&  icons = BarPills::tray(root);
                    for (size_t i = 0; i < icons.size(); i++)
                        if (p.x - left >= icons[i].first && p.x - left < icons[i].first + icons[i].second)
                            return std::format("{} {} {} {} {}", monitor->m_name, i, icons.size(), (int)(left - monitor->m_position.x) + icons[i].first, icons[i].second);
                }
        return "";
    }
}

void TrayClicks::shell(int pid) { g_shell = pid; }

void TrayClicks::init() {
    g_listeners.push_back(Event::bus()->m_events.input.mouse.button.listen([](const IPointer::SButtonEvent& e, Event::SCallbackInfo& info) {
        if (e.button != BTN_RIGHT || info.cancelled)
            return;
        if (e.state != WL_POINTER_BUTTON_STATE_PRESSED) {
            info.cancelled = std::exchange(g_taken, false);
            return;
        }
        if (g_shell <= 0 || kill(g_shell, 0) != 0)
            return;
        if (const auto icon = at(g_pInputManager->getMouseCoordsInternal()); !icon.empty()) {
            g_taken = info.cancelled = true;
            IPC::Socket2::sock()->postEvent({"liquidnix", "tray " + icon});
        }
    }));
}

void TrayClicks::release() { g_listeners.clear(), g_shell = 0, g_taken = false; }
