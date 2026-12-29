# The ESP-IDF project: a thin start in C (`main/`) and the program in Rust (`app/`),
# which `run.py` builds first and hands over as a library.
cmake_minimum_required(VERSION 3.22)
set(COMPONENTS main)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(solarpds)
