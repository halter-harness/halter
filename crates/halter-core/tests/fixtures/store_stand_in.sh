#!/bin/sh
# Stands in for the halter binary's snapshot mode: it answers the jobs a session asks of its
# checkpoint store, and keeps no copies. It runs in the store's folder, next to the workspace.
#
# Each snapshot adds the text of the workspace's state.txt to `seen`, and is named after its place
# in there. A file `answers/3` is run in place of the third snapshot's answer.

job=$(cat)
printf '%s\n' "$job" >> jobs
case $job in
*'"job":"open"'*)
    echo '{"answer":{"Ok":"2.43.0"}}'
    ;;
*'"job":"tidy"'*)
    echo '{"answer":{"Ok":{"dropped_sessions":0,"packed":false}}}'
    ;;
*'"job":"summary"'*)
    echo '{"answer":{"Ok":{"files":1,"left_out":[],"unnamed":0,"bytes":5,"oldest":"2027-01-10T12:00:00Z"}}}'
    ;;
*'"job":"snapshot"'*)
    cat ../workspace/state.txt >> seen
    number=$(($(wc -l < seen)))
    if [ -f "answers/$number" ]; then
        . "./answers/$number"
    else
        echo "{\"answer\":{\"Ok\":\"snapshot $number\"}}"
    fi
    ;;
esac
