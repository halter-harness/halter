#!/bin/sh
# Stands in for the halter binary's snapshot mode when it reads contents back from the store: it
# answers with the file `contents` in the store's folder, which it runs in. Asked about one path, it
# says that the project does not ignore it.

request=$(cat)
case "$request" in
    *'"job":"ignored"'*) echo '{"answer":{"Ok":[false]}}' ;;
    *) exec cat contents ;;
esac
