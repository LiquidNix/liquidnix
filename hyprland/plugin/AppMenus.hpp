#pragma once
#include <string>

// The menus of the apps for our own bar. Which protocols there are and why they live in a library of their own is in menus/menus.h.
// Nothing is offered until the shell asks for it.
namespace AppMenus {
    // liquidnix menus on | off | of WINDOW | register PID BUS PATH | gone PID
    std::string command(const std::string& arguments);
    void        release();
}
