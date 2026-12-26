cmake_minimum_required(VERSION 3.20)
cmake_policy(SET CMP0091 NEW)
project(StarfallWin VERSION 1.0.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

if(MSVC)
  add_compile_options(/W4 /utf-8)
else()
  add_compile_options(-Wall -Wextra -Werror)
endif()

enable_testing()
add_executable(overlay_core_test overlay_core_test.cpp)
add_test(NAME overlay_core COMMAND overlay_core_test)

if(WIN32)
  set(WEBVIEW2_DIR "" CACHE PATH "Extracted Microsoft.Web.WebView2 package")
  if(NOT EXISTS "${WEBVIEW2_DIR}/build/native/include/WebView2.h")
    message(FATAL_ERROR "Set -DWEBVIEW2_DIR (build.ps1 downloads and verifies it)")
  endif()

  add_executable(starfall-overlay starfall_overlay.cpp)
  target_link_libraries(starfall-overlay PRIVATE gdiplus gdi32 user32 shcore)

  add_executable(starfall-hud WIN32 starfall_hud.cpp)
  target_include_directories(starfall-hud SYSTEM PRIVATE "${WEBVIEW2_DIR}/build/native/include")
  target_link_libraries(starfall-hud PRIVATE user32 gdi32 ole32 oleaut32 uuid dwmapi)

  foreach(target starfall-overlay starfall-hud)
    target_compile_definitions(${target} PRIVATE UNICODE _UNICODE NOMINMAX WINVER=0x0A00 _WIN32_WINNT=0x0A00 NTDDI_VERSION=0x0A000007)
  endforeach()
  if(MINGW)
    target_link_options(overlay_core_test PRIVATE -static)
    target_link_options(starfall-overlay PRIVATE -static)
    target_link_options(starfall-hud PRIVATE -static -municode)
  endif()

  add_test(NAME overlay_self_test COMMAND starfall-overlay --self-test)
endif()
