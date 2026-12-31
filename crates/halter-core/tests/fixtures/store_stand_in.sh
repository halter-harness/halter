#!/bin/sh
# Stands in for the halter binary's snapshot mode: it answers the jobs a session asks of its
# checkpoint store, and keeps no copies. It runs in the store's folder, next to the workspace.
#
# Each snapshot adds the text of the workspace's state.txt to `seen`, and is named after its place
# in there. A file `answers/3` is run in place of the third snapshot's answer. A file
# `answers/copy` is run in place of the copying of the workspace, which is whole at once. A file
# `answers/compare` is run in place of the answer that nothing changed between two snapshots. No
# snapshot leaves anything out, or lacks what nobody had looked at yet, except as a file
# `answers/note 3` says it of the third one. With a file `no_summary`, the store can't be looked at.
#
# It starts no other program: a session asks for many jobs, and a busy Mac takes long to start one.

IFS= read -r job
printf '%s\n' "$job" >> jobs
case $job in
*'"job":"open"'*)
    echo '{"answer":{"Ok":"2.43.0"}}'
    ;;
*'"job":"tidy"'*)
    echo '{"answer":{"Ok":{"dropped_sessions":0,"packed":false}}}'
    ;;
*'"job":"summary"'*)
    # It holds as many files as the snapshot's number, to tell which one was asked about.
    [ -f no_summary ] && exit 1
    files=${job##*snapshot }
    files=${files%%\"*}
    echo '{"answer":{"Ok":{"files":'"$files"',"left_out":[],"unnamed":0,"not_watched":0,"bytes":5,"oldest_second":1799582400}}}'
    ;;
*'"job":"copy"'*)
    if [ -f answers/copy ]; then
        . ./answers/copy
    else
        echo '{"progress":{"copied":{"files":1,"read":1,"has_begun":true,"is_whole":true}}}'
        echo '{"answer":{"Ok":null}}'
    fi
    ;;
*'"job":"snapshot'*)
    while IFS= read -r line; do printf '%s\n' "$line" >> seen; done < ../workspace/state.txt
    number=0
    while read -r _; do number=$((number + 1)); done < seen
    if [ -f "answers/$number" ]; then
        . "./answers/$number"
    else
        echo "{\"answer\":{\"Ok\":\"snapshot $number\"}}"
    fi
    ;;
*'"job":"compare"'*)
    if [ -f answers/compare ]; then
        . ./answers/compare
    else
        echo '{"answer":{"Ok":[{"changes":[]}]}}'
    fi
    ;;
*'"job":"notes"'*)
    of=${job##*snapshot }
    of=${of%%\"*}
    if [ -f "answers/note $of" ]; then
        . "./answers/note $of"
        exit
    fi
    note='{"left_out":[],"unnamed":0,"modes":{"usual":420,"others":{}},"repository":null}'
    echo "{\"answer\":{\"Ok\":[$note,$note]}}"
    ;;
esac
