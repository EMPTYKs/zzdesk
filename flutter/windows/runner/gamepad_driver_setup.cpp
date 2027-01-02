#include "gamepad_driver_setup.h"

#include <bcrypt.h>
#include <shellapi.h>
#include <softpub.h>
#include <wintrust.h>
#include <winsvc.h>

#include <array>
#include <filesystem>
#include <vector>

namespace gamepad_driver_setup {
namespace {
constexpr wchar_t kInstaller[] = L"ViGEmBus_1.22.0_x64_x86_arm64.exe";
// Microsoft winget manifest, ViGEm.ViGEmBus 1.22.0; exact official release.
constexpr std::array<unsigned char, 32> kSha256 = {
    0x89, 0x22, 0x0a, 0x78, 0x65, 0x07, 0x6b, 0x34,
    0x28, 0x92, 0xf9, 0x88, 0x65, 0xf3, 0x49, 0x9f,
    0xb7, 0xc4, 0xcf, 0xd6, 0x73, 0x15, 0x9e, 0x89,
    0xd3, 0x52, 0xc3, 0x60, 0xfd, 0x01, 0x4c, 0x6a};
HANDLE installer_process = nullptr;
std::string last_result;

struct FileHandle {
  explicit FileHandle(const std::wstring& path)
      : handle(CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                           OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr)) {}
  ~FileHandle() { if (handle != INVALID_HANDLE_VALUE) CloseHandle(handle); }
  FileHandle(const FileHandle&) = delete;
  FileHandle& operator=(const FileHandle&) = delete;
  HANDLE handle;
};

bool ValidHash(HANDLE file) {
  if (file == INVALID_HANDLE_VALUE) return false;
  BY_HANDLE_FILE_INFORMATION info{};
  if (!GetFileInformationByHandle(file, &info) ||
      (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) ||
      info.nFileSizeHigh != 0 || info.nFileSizeLow != 6278576) return false;
  BCRYPT_ALG_HANDLE algorithm = nullptr;
  BCRYPT_HASH_HANDLE hash = nullptr;
  if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0)
    return false;
  DWORD object_size = 0, written = 0;
  bool ok = BCryptGetProperty(algorithm, BCRYPT_OBJECT_LENGTH,
      reinterpret_cast<PUCHAR>(&object_size), sizeof(object_size), &written, 0) >= 0;
  std::vector<UCHAR> object(ok ? object_size : 0);
  if (ok) ok = BCryptCreateHash(algorithm, &hash, object.data(), object_size,
                               nullptr, 0, 0) >= 0;
  std::array<UCHAR, 65536> buffer{};
  std::array<UCHAR, 32> digest{};
  DWORD count = 0;
  while (ok) {
    if (!ReadFile(file, buffer.data(), static_cast<DWORD>(buffer.size()), &count, nullptr)) {
      ok = false;
      break;
    }
    if (count == 0) break;
    ok = BCryptHashData(hash, buffer.data(), count, 0) >= 0;
  }
  if (ok) ok = BCryptFinishHash(hash, digest.data(), static_cast<ULONG>(digest.size()), 0) >= 0;
  if (hash) BCryptDestroyHash(hash);
  BCryptCloseAlgorithmProvider(algorithm, 0);
  return ok && digest == kSha256;
}

bool ValidSignature(const std::wstring& path, HANDLE file) {
  LARGE_INTEGER zero{};
  if (!SetFilePointerEx(file, zero, nullptr, FILE_BEGIN)) return false;
  WINTRUST_FILE_INFO info{};
  info.cbStruct = sizeof(info);
  info.pcwszFilePath = path.c_str();
  info.hFile = file;
  WINTRUST_DATA data{};
  data.cbStruct = sizeof(data);
  data.dwUIChoice = WTD_UI_NONE;
  data.fdwRevocationChecks = WTD_REVOKE_NONE;
  data.dwUnionChoice = WTD_CHOICE_FILE;
  data.pFile = &info;
  data.dwStateAction = WTD_STATEACTION_VERIFY;
  // Offline-capable local trust validation. Exact SHA-256 is independently pinned.
  data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
  GUID policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
  const LONG status = WinVerifyTrust(nullptr, &policy, &data);
  data.dwStateAction = WTD_STATEACTION_CLOSE;
  WinVerifyTrust(nullptr, &policy, &data);
  return status == ERROR_SUCCESS;
}

std::wstring InstallerPath() {
  std::array<wchar_t, 32768> module{};
  const DWORD length = GetModuleFileNameW(nullptr, module.data(),
                                           static_cast<DWORD>(module.size()));
  if (length == 0 || length >= module.size()) return {};
  return (std::filesystem::path(module.data()).parent_path() /
          L"redist" / L"gamepad" / kInstaller).wstring();
}

std::string DriverState() {
  SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT);
  if (!scm) return "unknown";
  SC_HANDLE service = OpenServiceW(scm, L"ViGEmBus", SERVICE_QUERY_STATUS);
  if (!service) {
    const DWORD error = GetLastError();
    CloseServiceHandle(scm);
    if (error != ERROR_SERVICE_DOES_NOT_EXIST) return "unknown";
    const std::wstring path = InstallerPath();
    return !path.empty() && GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES
               ? "missing" : "package_missing";
  }
  SERVICE_STATUS_PROCESS state{};
  DWORD bytes = 0;
  const BOOL queried = QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO,
      reinterpret_cast<LPBYTE>(&state), sizeof(state), &bytes);
  CloseServiceHandle(service);
  CloseServiceHandle(scm);
  if (!queried) return "unknown";
  return state.dwCurrentState == SERVICE_RUNNING ? "ready" : "installed";
}
}  // namespace

bool VerifyInstaller(const std::wstring& path) {
  FileHandle lock(path);
  return ValidHash(lock.handle) && ValidSignature(path, lock.handle);
}

std::string Status() {
  if (installer_process) {
    if (WaitForSingleObject(installer_process, 0) == WAIT_TIMEOUT)
      return "installing";
    DWORD exit = 1;
    GetExitCodeProcess(installer_process, &exit);
    CloseHandle(installer_process);
    installer_process = nullptr;
    if (exit == 3010 || exit == 1641) last_result = "restart_required";
    else if (exit == 1602 || exit == ERROR_CANCELLED) last_result = "cancelled";
    else if (exit != 0) last_result = "failed";
    else last_result = "";
  }
  const auto state = DriverState();
  if (state == "ready") { last_result.clear(); return state; }
  return !last_result.empty() ? last_result : state;
}

std::string Install(HWND owner) {
  if (installer_process) return Status();
  // Do not update or replace an existing driver, including one awaiting reboot.
  const auto state = DriverState();
  if (state != "missing") return state;
  const auto path = InstallerPath();
  // Hold a read-only, no-write/no-delete handle through verification and launch.
  FileHandle lock(path);
  if (!ValidHash(lock.handle) || !ValidSignature(path, lock.handle))
    return "invalid_package";
  last_result.clear();
  std::array<wchar_t, MAX_PATH> system_dir{};
  const UINT system_length = GetSystemDirectoryW(system_dir.data(),
                                                 static_cast<UINT>(system_dir.size()));
  if (system_length == 0 || system_length >= system_dir.size()) return "failed";
  SHELLEXECUTEINFOW launch{};
  launch.cbSize = sizeof(launch);
  launch.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
  launch.hwnd = owner;
  launch.lpVerb = L"runas";
  launch.lpFile = path.c_str();
  launch.lpDirectory = system_dir.data();
  launch.nShow = SW_SHOWNORMAL;
  // Official interactive installer, with normal Windows consent. No custom args.
  if (!ShellExecuteExW(&launch)) {
    return GetLastError() == ERROR_CANCELLED ? "cancelled" : "failed";
  }
  installer_process = launch.hProcess;
  return installer_process ? "installing" : "unknown";
}
}  // namespace gamepad_driver_setup