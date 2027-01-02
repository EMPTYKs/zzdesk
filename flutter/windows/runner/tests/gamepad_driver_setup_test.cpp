#include "../gamepad_driver_setup.h"
#include <filesystem>
#include <fstream>
#include <iostream>

int wmain(int argc, wchar_t** argv) {
  if (argc != 3) return 2;
  const std::wstring valid_path = argv[1], altered_path = argv[2];
  if (!gamepad_driver_setup::VerifyInstaller(valid_path)) {
    std::cerr << "Official installer hash / Authenticode check failed\n";
    return 1;
  }
  if (gamepad_driver_setup::VerifyInstaller(valid_path + L".absent") ||
      gamepad_driver_setup::VerifyInstaller(altered_path)) {
    std::cerr << "Missing or altered installer accepted\n";
    return 1;
  }
  std::cout << "3 native installer checks passed; no installer executed\n";
  return 0;
}