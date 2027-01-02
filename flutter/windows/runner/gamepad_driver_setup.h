#ifndef RUNNER_GAMEPAD_DRIVER_SETUP_H_
#define RUNNER_GAMEPAD_DRIVER_SETUP_H_

#include <windows.h>
#include <string>

namespace gamepad_driver_setup {
// Local-only, read-only status; never starts the driver.
std::string Status();
// Launches only the bundled, signed and hash-pinned official installer.
// No silent installation, command arguments, or remote RPC.
std::string Install(HWND owner);
// The same validation is used by installer launch and standalone tests.
bool VerifyInstaller(const std::wstring& path);
}  // namespace gamepad_driver_setup

#endif