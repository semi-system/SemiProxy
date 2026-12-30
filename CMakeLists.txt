cmake_minimum_required(VERSION 3.28)
project(semiproxy VERSION 0.1.0 LANGUAGES C CXX)

option(SANITIZE "Build the C++ side with AddressSanitizer and UBSan" OFF)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_AUTOMOC ON)
set(CMAKE_CXX_SCAN_FOR_MODULES OFF)
if(UNIX)
  # Only what is really used. CMake would add a library for OpenGL that some systems keep in a package of its own.
  set(OpenGL_GL_PREFERENCE LEGACY)
  add_link_options(-Wl,--as-needed)
endif()

find_package(Qt6 6.10 REQUIRED COMPONENTS Core Gui Widgets Network Test)
qt_standard_project_setup(REQUIRES 6.10)

include(FetchContent)
FetchContent_Declare(Corrosion
  GIT_REPOSITORY https://github.com/corrosion-rs/corrosion.git
  GIT_TAG v0.6.1
  GIT_SHALLOW TRUE)
FetchContent_Declare(Scintilla
  URL https://www.scintilla.org/scintilla570.tgz
  URL_HASH SHA256=cc9a20bb7ce9fdd8f4ef32a7ba69fa252fcab47f80a149acaa4f5dd597ea1d01
  # It has no CMakeLists.txt, so this only unpacks it.
  SOURCE_SUBDIR none)
FetchContent_MakeAvailable(Corrosion Scintilla)

# The editor. Before our own warnings are turned on.
file(GLOB scintilla_sources CONFIGURE_DEPENDS "${scintilla_SOURCE_DIR}/src/*.cxx" "${scintilla_SOURCE_DIR}/qt/ScintillaEditBase/*.cpp"
  "${scintilla_SOURCE_DIR}/qt/ScintillaEditBase/*.h")
qt_add_library(scintilla STATIC ${scintilla_sources})
target_include_directories(scintilla SYSTEM PUBLIC "${scintilla_SOURCE_DIR}/include" "${scintilla_SOURCE_DIR}/src"
  "${scintilla_SOURCE_DIR}/qt/ScintillaEditBase" third_party/scintilla-qt)
target_compile_definitions(scintilla PUBLIC SCINTILLA_QT=1 EXPORT_IMPORT_API= PRIVATE $<$<CONFIG:Release>:NDEBUG=1>)
target_link_libraries(scintilla PUBLIC Qt6::Widgets)
if(NOT MSVC)
  # Nobody looks for faults in there, and it is what makes large messages slow.
  target_compile_options(scintilla PRIVATE $<$<CONFIG:Debug>:-O2>)
endif()
corrosion_import_crate(MANIFEST_PATH Cargo.toml CRATES semi-bridge LOCKED)

if(MSVC)
  add_compile_options(/W4 /utf-8)
else()
  add_compile_options(-Wall -Wextra -Wno-missing-field-initializers)
endif()
if(SANITIZE)
  add_compile_options(-fsanitize=address,undefined -fno-omit-frame-pointer)
  add_link_options(-fsanitize=address,undefined)
endif()
add_compile_definitions(APP_VERSION="${PROJECT_VERSION}")

corrosion_add_cxxbridge(semi_bridge_cxx CRATE semi_bridge FILES lib.rs)
# What Rust calls. Apart from the rest, so that it is there for whoever links the bridge.
qt_add_library(app_waker STATIC app/core/UiWaker.cpp app/core/UiWaker.h)
target_include_directories(app_waker PUBLIC app/core)
target_link_libraries(app_waker PUBLIC Qt6::Core)
target_link_libraries(semi_bridge_cxx PUBLIC app_waker)
if(WIN32)
  # OpenSSL, inside the Rust library, needs these but does not say so.
  target_link_libraries(semi_bridge_cxx PUBLIC bcrypt crypt32 ws2_32 userenv ntdll)
endif()

qt_add_library(app_core STATIC app/core/CoreClient.cpp app/core/CoreClient.h app/core/Types.h)
target_include_directories(app_core PUBLIC app/core)
target_link_libraries(app_core PUBLIC app_waker PRIVATE semi_bridge_cxx)

qt_add_library(app_theme STATIC app/theme/Tokens.cpp app/theme/Tokens.h app/theme/SemiStyle.cpp app/theme/SemiStyle.h)
target_include_directories(app_theme PUBLIC app/theme)
target_link_libraries(app_theme PUBLIC Qt6::Widgets)
qt_add_resources(app_theme fonts PREFIX /fonts BASE app/fonts FILES
  app/fonts/JetBrainsMonoNL-Regular.ttf app/fonts/JetBrainsMonoNL-Bold.ttf app/fonts/Inter-Regular.ttf app/fonts/Inter-SemiBold.ttf)

qt_add_library(app_editor STATIC app/editor/MessageEditor.cpp app/editor/MessageEditor.h app/editor/HexView.cpp app/editor/HexView.h
  app/editor/MessagePane.cpp app/editor/MessagePane.h app/editor/Handover.cpp app/editor/Handover.h)
target_include_directories(app_editor PUBLIC app/editor app/core)
target_link_libraries(app_editor PUBLIC app_theme app_core scintilla)

qt_add_library(app_common STATIC app/common/DataTable.cpp app/common/DataTable.h app/common/RequestTabs.cpp app/common/RequestTabs.h
  app/common/RuleList.cpp app/common/RuleList.h)
target_include_directories(app_common PUBLIC app/common)
target_link_libraries(app_common PUBLIC app_theme)

qt_add_library(app_history STATIC app/history/HistoryModel.cpp app/history/HistoryModel.h app/history/HistoryPage.cpp app/history/HistoryPage.h)
target_include_directories(app_history PUBLIC app/history)
target_link_libraries(app_history PUBLIC app_common app_editor app_core)

qt_add_library(app_settings STATIC app/settings/AppSettings.cpp app/settings/AppSettings.h app/settings/SettingsDialog.cpp app/settings/SettingsDialog.h)
target_include_directories(app_settings PUBLIC app/settings)
target_link_libraries(app_settings PUBLIC app_theme app_core Qt6::Network)

qt_add_library(app_tools STATIC app/intercept/InterceptPage.cpp app/intercept/InterceptPage.h app/intercept/ReplacePage.cpp app/intercept/ReplacePage.h
  app/repeater/RepeaterPage.cpp app/repeater/RepeaterPage.h app/repeater/RepeaterTab.cpp app/repeater/RepeaterTab.h
  app/repeater/TargetDialog.cpp app/repeater/TargetDialog.h app/target/ScopePage.cpp app/target/ScopePage.h
  app/websocket/FrameModel.cpp app/websocket/FrameModel.h app/websocket/WebSocketsPage.cpp app/websocket/WebSocketsPage.h
  app/target/SiteMapPage.cpp app/target/SiteMapPage.h app/target/SiteModel.cpp app/target/SiteModel.h
  app/decoder/DecoderPage.cpp app/decoder/DecoderPage.h app/comparer/ComparerPage.cpp app/comparer/ComparerPage.h
  app/comparer/CompareWindow.cpp app/comparer/CompareWindow.h
  app/intruder/AttackWindow.cpp app/intruder/AttackWindow.h app/intruder/IntruderPage.cpp app/intruder/IntruderPage.h
  app/intruder/IntruderTab.cpp app/intruder/IntruderTab.h app/intruder/PayloadPanel.cpp app/intruder/PayloadPanel.h
  app/intruder/RuleDialog.cpp app/intruder/RuleDialog.h
  app/intruder/ResultModel.cpp app/intruder/ResultModel.h)
target_include_directories(app_tools PUBLIC app/intercept app/repeater app/target app/intruder app/decoder app/comparer app/websocket)
target_link_libraries(app_tools PUBLIC app_common app_editor app_core app_history)

qt_add_library(app_shell STATIC app/shell/BannerBar.cpp app/shell/BannerBar.h app/shell/MainWindow.cpp app/shell/MainWindow.h)
target_include_directories(app_shell PUBLIC app/shell)
target_link_libraries(app_shell PUBLIC app_history app_settings app_tools)

qt_add_executable(semiproxy WIN32 app/main.cpp)
qt_add_resources(semiproxy icon PREFIX /icon BASE app/icon FILES app/icon/semiproxy.png)
if(WIN32)
  configure_file(app/icon/semiproxy.rc.in semiproxy.rc @ONLY)
  target_sources(semiproxy PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/semiproxy.rc")
endif()
target_link_libraries(semiproxy PRIVATE app_shell)

enable_testing()
function(app_test name)
  add_executable(${name} app/tests/${name}.cpp)
  target_link_libraries(${name} PRIVATE Qt6::Test ${ARGN})
  add_test(NAME ${name} COMMAND ${name})
  # Without the second one Windows shows nothing of a failed test.
  set_tests_properties(${name} PROPERTIES
    ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_FORCE_STDERR_LOGGING=1;LSAN_OPTIONS=suppressions=${CMAKE_SOURCE_DIR}/tools/lsan.supp" TIMEOUT 120)
endfunction()

app_test(tst_smoke semi_bridge_cxx)
app_test(tst_core app_core Qt6::Network)
app_test(tst_theme app_shell)
app_test(tst_editor app_editor)
app_test(tst_history app_history)
app_test(tst_project app_shell)
app_test(tst_tools app_shell Qt6::Network)
app_test(tst_intruder app_shell Qt6::Network)
# The application itself, from the command line to the first picture of its window.
add_test(NAME starts COMMAND semiproxy --demo 200 --data "${CMAKE_BINARY_DIR}/started" --screenshot "${CMAKE_BINARY_DIR}/started.png")
set_tests_properties(starts PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_FORCE_STDERR_LOGGING=1;LSAN_OPTIONS=suppressions=${CMAKE_SOURCE_DIR}/tools/lsan.supp" TIMEOUT 30)
