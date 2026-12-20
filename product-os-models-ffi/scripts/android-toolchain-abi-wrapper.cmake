# Wrapper around the NDK CMake toolchain that sets ANDROID_ABI from the
# environment. Some cmake-driven native deps do not pass -DANDROID_ABI, so the
# NDK defaults to armeabi-v7a unless we forward the ABI selected by the build
# script.
#
# Requires: ANDROID_NDK_HOME and (for correct ABI) ANDROID_ABI in the environment.
cmake_minimum_required(VERSION 3.6.0)
if(DEFINED ENV{ANDROID_ABI} AND NOT DEFINED ANDROID_ABI)
  set(ANDROID_ABI "$ENV{ANDROID_ABI}")
endif()
if(DEFINED ENV{ANDROID_NDK_HOME})
  set(ANDROID_NDK "$ENV{ANDROID_NDK_HOME}")
endif()
include("${ANDROID_NDK}/build/cmake/android.toolchain.cmake")
