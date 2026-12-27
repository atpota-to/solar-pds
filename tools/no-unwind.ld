/* Leaves the unwinding tables out of a static build. tools/build-static.sh
   says why nothing misses them. */
SECTIONS { /DISCARD/ : { *(.eh_frame .gcc_except_table .gcc_except_table.*) } }
INSERT AFTER .text;
