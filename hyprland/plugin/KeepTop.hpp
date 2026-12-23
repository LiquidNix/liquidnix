#pragma once
#include <hyprland/src/plugins/PluginAPI.hpp>

// A window of ours that changes its own height keeps its top edge, as NSWindow does. Hyprland keeps its middle.
namespace KeepTop {
    void init(HANDLE handle);
    void release(HANDLE handle);
}
