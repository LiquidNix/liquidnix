#pragma once
#include <hyprland/src/desktop/DesktopTypes.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/render/Context.hpp>

// In our own session: the wallpaper from the very first picture on, until the program that shows it is ready.
namespace FirstPicture {
    void init(HANDLE handle);
    void draw(Render::CRenderContext& ctx, const PHLMONITOR& monitor); // above the wallpaper, below everything else
    void release(HANDLE handle);
}
