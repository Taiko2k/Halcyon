# Read by CMake when whisper-rs-sys builds whisper.cpp (.cargo/config.toml sets it up).
# Newer glslc versions refuse to optimize a shader that sets its rounding mode twice, and some of
# whisper.cpp's shaders include rte.glsl twice. Give that file an include guard, in the build's own
# copy of the source. Can go once whisper-rs-sys ships a whisper.cpp that has one.
set(_rte "${CMAKE_SOURCE_DIR}/ggml/src/ggml-vulkan/vulkan-shaders/rte.glsl")
if(EXISTS "${_rte}")
  file(READ "${_rte}" _text)
  if(NOT _text MATCHES "#ifndef|#pragma once")
    file(WRITE "${_rte}" "#ifndef RTE_GLSL\n#define RTE_GLSL\n${_text}\n#endif\n")
  endif()
endif()
