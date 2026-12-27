# NeuTTS for voxctrl-neutts-sidecar: Neuphonic's sources at one commit, checked
# against their SHA-256 and built into static libraries, which build.rs links.
# Their build downloads ggml and ICU the same way. The voices, word lists and
# licences to embed are left in <build>/embed.
cmake_minimum_required(VERSION 3.20)
project(voxctrl_neutts C CXX)
include(FetchContent)
if(POLICY CMP0135)
    cmake_policy(SET CMP0135 NEW)
endif()

# v2.0.1. VOXCTRL_NEUTTS_DIR (build.rs) names a copy on disk instead.
set(NEUTTS_COMMIT_PIN 508ae30ef672c0c523365d1671fbbd29851ada4d)
set(VOXCTRL_NEUTTS_DIR "" CACHE PATH "the neutts sources, at that commit")
if(VOXCTRL_NEUTTS_DIR)
    set(src ${VOXCTRL_NEUTTS_DIR})
else()
    FetchContent_Declare(neutts_src
        URL https://github.com/neuphonic/neutts/archive/${NEUTTS_COMMIT_PIN}.tar.gz
        URL_HASH SHA256=ee4e683985c4013c427dcf4b32611538d73ad4799f0d492751dac5297e020a86
        SOURCE_SUBDIR not-built-from-here)
    FetchContent_MakeAvailable(neutts_src)
    set(src ${neutts_src_SOURCE_DIR})
endif()

# No usage reports: compiled out, with nowhere to send them.
set(NEUTTS_TELEMETRY_DEFAULT "-1" CACHE STRING "" FORCE)
set(NEUTTS_TELEMETRY_URL "" CACHE STRING "" FORCE)
# Chinese adds 14 MB of data and Japanese a 107 MB dictionary: not offered.
set(NEUTTS_CHINESE OFF CACHE BOOL "" FORCE)
set(NEUTTS_JAPANESE OFF CACHE BOOL "" FORCE)
set(NEUTTS_CLI OFF CACHE BOOL "" FORCE)
set(NEUTTS_SHARED OFF CACHE BOOL "" FORCE)
# AVX2 at least; the few faster kernels are picked by the CPU it runs on.
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
add_subdirectory(${src}/runtime neutts EXCLUDE_FROM_ALL)

set(embed ${CMAKE_CURRENT_BINARY_DIR}/embed)
file(REMOVE_RECURSE ${embed})
file(COPY ${CMAKE_CURRENT_BINARY_DIR}/neutts-data/ DESTINATION ${embed}/data)
foreach(voice amelia oscar jonas lucia camille lena felix carmen diego chloe louis giulia marco minji junho rafael beatriz)
    file(COPY ${src}/neutts/voices/${voice}.mtv DESTINATION ${embed}/voices)
endforeach()
file(COPY ${src}/neutts/voices/VOICES.md DESTINATION ${embed}/voices)
file(COPY ${src}/LICENSE ${src}/runtime/THIRD_PARTY_NOTICES.md ${src}/runtime/licenses DESTINATION ${embed})
