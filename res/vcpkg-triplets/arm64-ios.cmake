# iOS device, not the Apple Silicon host's macOS SDK. The pinned vcpkg
# community triplet does not explicitly set a sysroot for arm64.
set(VCPKG_TARGET_ARCHITECTURE arm64)
set(VCPKG_CRT_LINKAGE dynamic)
set(VCPKG_LIBRARY_LINKAGE static)
set(VCPKG_CMAKE_SYSTEM_NAME iOS)
set(VCPKG_OSX_ARCHITECTURES arm64)
set(VCPKG_OSX_SYSROOT iphoneos)
# Match flutter/ios/Podfile and Runner.xcodeproj.
set(VCPKG_OSX_DEPLOYMENT_TARGET 15.0)
