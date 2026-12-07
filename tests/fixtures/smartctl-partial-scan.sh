#!/bin/sh
if [ "$1" = "--scan-open" ]; then
    printf '%s' '{"devices":[{"name":"/dev/sda","type":"megaraid,0"},{"name":"/dev/sda","type":"megaraid,1"},{"name":"/dev/sda","type":"megaraid,2"}]}'
    exit 0
fi
case "$4" in
    megaraid,0) printf '%s' '{"temperature":{"current":31}}'; exit 8 ;;
    megaraid,1) printf '%s' '{"temperature":{"current":42}}'; exit 4 ;;
    *) exit 2 ;;
esac
