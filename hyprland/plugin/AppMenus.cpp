#include "AppMenus.hpp"
extern "C" {
#include "menus/menus.h"
}
#include <hyprland/src/Compositor.hpp>
#include <hyprland/src/debug/log/Logger.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowBackend.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopManager.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <dlfcn.h>
#include <filesystem>
#include <sstream>

namespace {
    struct Library {
        decltype(&liquidnix_menus_offer)      offer;
        decltype(&liquidnix_menus_tell)       tell;
        decltype(&liquidnix_menus_of)         of;
        decltype(&liquidnix_menus_register)   add;
        decltype(&liquidnix_menus_registered) registered;
    };
    UP<SEventLoopDoLaterLock> g_later;

    void changed() { // it comes in the middle of a request, and several at once
        if (!g_later)
            g_later = g_pEventLoopManager->doLaterLock([] {
                g_later.reset();
                IPC::Socket2::sock()->postEvent({"liquidnix", "menus"});
            });
    }

    // The one that is there already, even if the file is newer: apps have objects of it.
    const Library* library() {
        static Library l{};
        static bool    tried = false;
        if (tried)
            return l.offer ? &l : nullptr;
        tried = true;
        if (!dlsym(RTLD_DEFAULT, "liquidnix_menus_offer")) {
            Dl_info here{};
            dladdr((void*)&AppMenus::command, &here);
            const auto path = std::filesystem::path(here.dli_fname ? here.dli_fname : "").parent_path() / "liquidnix-menus.so";
            if (!dlopen(path.c_str(), RTLD_NOW | RTLD_GLOBAL | RTLD_NODELETE)) {
                Log::logger->log(Log::ERR, "[liquidnix] menus of apps: {}", dlerror());
                return nullptr;
            }
        }
        const auto get = [](auto& f, const char* name) { f = (std::remove_reference_t<decltype(f)>)dlsym(RTLD_DEFAULT, name); };
        get(l.offer, "liquidnix_menus_offer"), get(l.tell, "liquidnix_menus_tell"), get(l.of, "liquidnix_menus_of");
        get(l.add, "liquidnix_menus_register"), get(l.registered, "liquidnix_menus_registered");
        l.tell(changed);
        return &l;
    }

    const char* of(const Library& l, const PHLWINDOW& w) {
        const auto surface = w && w->wlSurface() ? w->wlSurface()->resource() : nullptr;
        return surface && surface->getResource() ? l.of(surface->getResource()->resource()) : nullptr;
    }
}

std::string AppMenus::command(const std::string& arguments) {
    std::istringstream words(arguments);
    std::string        what, bus, path;
    words >> what;
    const auto l = library();
    if (!l)
        return "the library is missing";
    if (what == "on" || what == "off")
        l->offer(g_pCompositor->m_wlDisplay, what == "on");
    else if (what == "register") {
        int pid = 0;
        if (words >> pid >> bus >> path && pid > 0)
            l->add(pid, bus.c_str(), path.c_str());
    } else if (what == "gone") {
        int pid = 0;
        if (words >> pid && pid > 0)
            l->add(pid, nullptr, nullptr);
    } else if (what == "of") {
        words >> path;
        PHLWINDOW w;
        for (const auto& o : Desktop::windowState()->windows())
            if (o && std::format("{:#x}", (uintptr_t)o.get()) == path)
                w = o;
        if (!w)
            return "";
        if (const auto own = of(*l, w))
            return own;
        if (const auto registered = l->registered(w->backend().pid()))
            return registered;
        // A dialog has none: those of its app, as on the Mac
        for (const auto& o : Desktop::windowState()->windows())
            if (o && o->mapped() && o != w && o->backend().pid() == w->backend().pid())
                if (const auto other = of(*l, o))
                    return other;
        return "";
    } else
        return "unknown";
    return "ok";
}

void AppMenus::release() {
    g_later.reset();
    if (dlsym(RTLD_DEFAULT, "liquidnix_menus_offer"))
        if (const auto l = library())
            l->offer(g_pCompositor->m_wlDisplay, false), l->tell(nullptr); // nobody would show them
}
