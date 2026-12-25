# NASM is required to build AOM
vcpkg_find_acquire_program(NASM)
get_filename_component(NASM_EXE_PATH ${NASM} DIRECTORY)
vcpkg_add_to_path(${NASM_EXE_PATH})

# Perl is required to build AOM
vcpkg_find_acquire_program(PERL)
get_filename_component(PERL_PATH ${PERL} DIRECTORY)
vcpkg_add_to_path(${PERL_PATH})

if(DEFINED ENV{USE_AOM_391})
    set(AOM_CONFIG_PATH "lib/cmake/aom")
    vcpkg_from_git(
        OUT_SOURCE_PATH SOURCE_PATH
        URL "https://aomedia.googlesource.com/aom"
        REF 8ad484f8a18ed1853c094e7d3a4e023b2a92df28 # 3.9.1
        PATCHES
            aom-uninitialized-pointer-3.9.1.diff
            aom-avx2.diff
            aom-install.diff
    )
else()
    set(AOM_CONFIG_PATH "lib/cmake/AOM")
    vcpkg_from_git(
        OUT_SOURCE_PATH SOURCE_PATH
        URL "https://aomedia.googlesource.com/aom"
        REF 03087864cf4bea6abb0d28f95cf7843511413d8f # 3.14.1
        PATCHES
            aom-uninitialized-pointer.diff
    )
endif()

set(aom_target_cpu "")
if(VCPKG_TARGET_IS_UWP OR (VCPKG_TARGET_IS_WINDOWS AND VCPKG_TARGET_ARCHITECTURE MATCHES "^arm"))
    # UWP + aom's assembler files result in weirdness and build failures
    # Also, disable assembly on ARM and ARM64 Windows to fix compilation issues.
    set(aom_target_cpu "-DAOM_TARGET_CPU=generic")
endif()

if(VCPKG_TARGET_ARCHITECTURE STREQUAL "arm" AND VCPKG_TARGET_IS_LINUX)
  set(aom_target_cpu "-DENABLE_NEON=OFF")
endif()

# The Android NDK ships clang as the assembler driver, but aom's CMake
# hard-codes the GNU assembler name `as` for non-Darwin/Windows targets and
# that binary does not exist in modern NDKs. Point ASM at the NDK clang so
# the enable_language(ASM) probe succeeds on Android.
set(aom_asm_opt "")
if(VCPKG_TARGET_IS_ANDROID)
  if(VCPKG_TARGET_ARCHITECTURE STREQUAL "arm64")
    set(aom_asm_triplet "aarch64-linux-android")
  elseif(VCPKG_TARGET_ARCHITECTURE STREQUAL "arm")
    set(aom_asm_triplet "armv7a-linux-androideabi")
  elseif(VCPKG_TARGET_ARCHITECTURE STREQUAL "x64")
    set(aom_asm_triplet "x86_64-linux-android")
  elseif(VCPKG_TARGET_ARCHITECTURE STREQUAL "x86")
    set(aom_asm_triplet "i686-linux-android")
  endif()
  if(VCPKG_HOST_IS_WINDOWS)
    set(aom_asm_glob_suffix ".cmd")
  else()
    set(aom_asm_glob_suffix "")
  endif()
  file(GLOB aom_asm_compiler_list
       "$ENV{ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/*/bin/${aom_asm_triplet}*-clang${aom_asm_glob_suffix}")
  if(aom_asm_compiler_list)
    list(GET aom_asm_compiler_list 0 aom_asm_compiler)
    set(aom_asm_opt "-DCMAKE_ASM_COMPILER=${aom_asm_compiler}")
  endif()
endif()

vcpkg_cmake_configure(
    SOURCE_PATH ${SOURCE_PATH}
    OPTIONS
        ${aom_target_cpu}
        ${aom_asm_opt}
        -DENABLE_DOCS=OFF
        -DENABLE_EXAMPLES=OFF
        -DENABLE_TESTDATA=OFF
        -DENABLE_TESTS=OFF
        -DENABLE_TOOLS=OFF
)

vcpkg_cmake_install()

vcpkg_copy_pdbs()

vcpkg_fixup_pkgconfig()

if(VCPKG_TARGET_IS_WINDOWS)
  vcpkg_replace_string("${CURRENT_PACKAGES_DIR}/lib/pkgconfig/aom.pc" " -lm" "")
  if(NOT VCPKG_BUILD_TYPE)
    vcpkg_replace_string("${CURRENT_PACKAGES_DIR}/debug/lib/pkgconfig/aom.pc" " -lm" "")
  endif()
endif()

# Move cmake configs
vcpkg_cmake_config_fixup(CONFIG_PATH ${AOM_CONFIG_PATH})

# Remove duplicate files
file(REMOVE_RECURSE ${CURRENT_PACKAGES_DIR}/debug/include
                    ${CURRENT_PACKAGES_DIR}/debug/share)

# Handle copyright
file(INSTALL ${SOURCE_PATH}/LICENSE DESTINATION ${CURRENT_PACKAGES_DIR}/share/${PORT} RENAME copyright)

vcpkg_fixup_pkgconfig()
