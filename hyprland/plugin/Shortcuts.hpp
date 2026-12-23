#pragma once
#include <string>

// Pauses the bindings of the user's configuration that have the same key as one of ours (../shell/src/shortcuts.rs), and gives them back.
namespace Shortcuts {
    std::string command(const std::string& what); // take; apps: the same, and Meta in apps is Control; give; close; or nothing
    void        release();
}
