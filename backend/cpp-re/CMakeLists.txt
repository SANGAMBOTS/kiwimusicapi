cmake_minimum_required(VERSION 3.16)
project(kiwi_re LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

add_library(kiwi_re SHARED src/re_crypto.cpp)
target_include_directories(kiwi_re PUBLIC include)

add_executable(kiwi_re_cli src/cli.cpp src/re_crypto.cpp)
target_include_directories(kiwi_re_cli PUBLIC include)
