# The ESP-IDF project: a thin start in C (`main/`) and the program in Rust (`app/`),
# which `run.py` builds first and hands over as a library.
cmake_minimum_required(VERSION 3.22)
set(COMPONENTS main)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(solarpds)

# Two things of lwIP that ESP-IDF has no setting for. An answer about the time has to come from
# who was asked, and be to the last thing asked: without this anybody's is taken. And sixteen
# names can be looked up at once, where there is room for four: the server lets strangers have
# eight looked up, and those must not keep out the ones that it needs itself.
idf_component_get_property(lwip lwip COMPONENT_LIB)
target_compile_definitions(${lwip} PRIVATE SNTP_CHECK_RESPONSE=2 DNS_TABLE_SIZE=16)
