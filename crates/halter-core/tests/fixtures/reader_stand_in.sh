#!/bin/sh
# Stands in for the halter binary's reader mode. A file it gets holds the answer: the reply on its
# first line, and what comes after it is the picture or the text.
#
# A file that begins with the words `never answers` gets no answer. One whose reply says that it is a
# PDF gets that line alone, unless the text of a PDF was asked for, which takes the second line on.

read -r request
read -r reply
case $reply in
"never answers")
    exec sleep 100
    ;;
*'"kind":"pdf"'*)
    case $request in
    *'"pdf_text"'*) cat ;;
    *) printf '%s\n' "$reply" ;;
    esac
    ;;
*)
    printf '%s\n' "$reply"
    cat
    ;;
esac
