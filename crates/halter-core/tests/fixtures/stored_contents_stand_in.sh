#!/bin/sh
# Stands in for the halter binary's snapshot mode when it reads contents back from the store: it
# answers with the file `contents` in the store's folder, which it runs in.

cat > /dev/null
cat contents
