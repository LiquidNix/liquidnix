#pragma once
#include <hyprland/src/plugins/PluginAPI.hpp>

// The slide from one workspace to another, moved by the loop of the Dock's SpaceSwitcher. Numbers.
namespace Spaces {
    void init(HANDLE handle);
    void release(HANDLE handle);
}
