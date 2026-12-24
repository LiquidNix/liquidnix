#include "KeepTop.hpp"

#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/layout/target/WindowTarget.hpp>
#include <hyprland/src/plugins/HookSystem.hpp>

namespace {
    CFunctionHook* g_hook = nullptr;
    using FClamp          = bool (*)(Layout::CWindowTarget*, std::optional<Vector2D>, std::optional<Vector2D>);

    bool clamp(Layout::CWindowTarget* target, std::optional<Vector2D> min, std::optional<Vector2D> max) {
        const auto before  = target->position();
        const bool changed = reinterpret_cast<FClamp>(g_hook->m_original)(target, min, max);
        const auto w       = target->window();
        if (!changed || !w || !w->mapped() || !target->floating() || !w->metadata().appID().starts_with("liquidnix-") ||
            w->metadata().appID() == "liquidnix-finder-look") // Quick Look grows from its middle: a tall page would end below the screen
            return changed;
        const auto now = target->position();
        target->setPositionGlobal(CBox{now.x, before.y, now.w, now.h});
        target->warpPositionSize(); // the window has already drawn this size: each step of its own movement
        return changed;
    }
}

void KeepTop::init(HANDLE handle) {
    for (const auto& f : HyprlandAPI::findFunctionsByName(handle, "clampWindowSize"))
        if (f.demangled.contains("CWindowTarget::")) {
            g_hook = HyprlandAPI::createFunctionHook(handle, f.address, (void*)clamp);
            if (g_hook && !g_hook->hook())
                HyprlandAPI::removeFunctionHook(handle, g_hook), g_hook = nullptr;
            break;
        }
}

void KeepTop::release(HANDLE handle) {
    if (g_hook)
        HyprlandAPI::removeFunctionHook(handle, g_hook), g_hook = nullptr;
}
